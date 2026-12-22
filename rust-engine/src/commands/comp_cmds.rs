//! Composition, Time, Marker, Playback, View, Window, Timeline, Flowchart, and Tool commands.

#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};

use crate::export::{ExrWriteOptions, encode_png, write_exr_frame};
use crate::model::{
    Comp, FrameRate, Marker, OutputFormat, PropValue, Property, RenderQueueItem,
};
use crate::render3d::CameraView;
use crate::session::{StudioSession, ViewerGuide};

use super::{CommandSpec, cmd, empty_schema, get_bool, get_f64, get_str, get_u64, get_usize, parse_color};

pub fn catalog() -> Vec<CommandSpec> {
    let mut list = vec![
        // Comp (28)
        cmd("comp.new", "New Composition", "Composition", "Ctrl+N", "Create a new composition and make it active.", json!({"type":"object","properties":{"name":{"type":"string"},"width":{"type":"integer"},"height":{"type":"integer"},"fps":{"type":"number"},"duration":{"type":"number"},"bgColor":{}}})),
        cmd("comp.info", "Composition Info", "Composition", "", "Return detailed composition settings, markers, and layer summary.", json!({"type":"object","properties":{"comp":{}}})),
        cmd("comp.settings", "Composition Settings", "Composition", "Ctrl+K", "Update composition name, size, frame rate, duration, and background color.", json!({"type":"object","properties":{"comp":{},"name":{"type":"string"},"width":{"type":"integer"},"height":{"type":"integer"},"fps":{"type":"number"},"duration":{"type":"number"},"bgColor":{}}})),
        cmd("comp.duplicate", "Duplicate Composition", "Composition", "", "Duplicate a composition.", json!({"type":"object","properties":{"comp":{}}})),
        cmd("comp.delete", "Delete Composition", "Composition", "", "Delete a composition from the project.", json!({"type":"object","properties":{"comp":{}}})),
        cmd("comp.rename", "Rename Composition", "Composition", "", "Rename a composition.", json!({"type":"object","required":["name"],"properties":{"comp":{},"name":{"type":"string"}}})),
        cmd("comp.setActive", "Activate Composition", "Composition", "", "Set the active composition by id or name.", json!({"type":"object","required":["comp"],"properties":{"comp":{}}})),
        cmd("comp.setSize", "Set Composition Size", "Composition", "", "Set composition width and height.", json!({"type":"object","required":["width","height"],"properties":{"comp":{},"width":{"type":"integer"},"height":{"type":"integer"}}})),
        cmd("comp.setDuration", "Set Composition Duration", "Composition", "", "Set composition duration in seconds.", json!({"type":"object","required":["duration"],"properties":{"comp":{},"duration":{"type":"number"}}})),
        cmd("comp.setFrameRate", "Set Composition Frame Rate", "Composition", "", "Set composition frame rate in fps.", json!({"type":"object","required":["fps"],"properties":{"comp":{},"fps":{"type":"number"}}})),
        cmd("comp.setBgColor", "Background Color", "Composition", "Ctrl+Shift+B", "Set composition background RGBA color.", json!({"type":"object","required":["color"],"properties":{"comp":{},"color":{}}})),
        cmd("comp.setWorkArea", "Set Work Area", "Composition", "", "Set composition work area start and duration.", json!({"type":"object","properties":{"comp":{},"start":{"type":"number"},"duration":{"type":"number"},"end":{"type":"number"}}})),
        cmd("comp.trimToWorkArea", "Trim Comp to Work Area", "Composition", "Ctrl+Shift+X", "Trim composition duration and layer timings to the work area.", json!({"type":"object","properties":{"comp":{}}})),
        cmd("comp.cropToRegionOfInterest", "Crop Comp to Region of Interest", "Composition", "", "Crop composition bounds to the current Region of Interest.", empty_schema()),
        cmd("comp.setShutterAngle", "Set Shutter Angle", "Composition", "", "Set motion blur shutter angle (0..720 degrees).", json!({"type":"object","required":["angle"],"properties":{"comp":{},"angle":{"type":"number"}}})),
        cmd("comp.setShutterPhase", "Set Shutter Phase", "Composition", "", "Set motion blur shutter phase (-360..360 degrees).", json!({"type":"object","required":["phase"],"properties":{"comp":{},"phase":{"type":"number"}}})),
        cmd("comp.setMotionBlurSamples", "Set Motion Blur Samples", "Composition", "", "Set motion blur samples per frame (2..64).", json!({"type":"object","required":["samples"],"properties":{"comp":{},"samples":{"type":"integer"}}})),
        cmd("comp.toggleMotionBlur", "Toggle Comp Motion Blur", "Composition", "", "Enable or disable composition-level motion blur.", json!({"type":"object","properties":{"comp":{},"enabled":{"type":"boolean"}}})),
        cmd("comp.toggleDraft3d", "Toggle Draft 3D", "Composition", "", "Enable or disable Draft 3D viewport mode.", json!({"type":"object","properties":{"comp":{},"enabled":{"type":"boolean"}}})),
        cmd("comp.toggleHideShy", "Toggle Hide Shy Layers", "Composition", "", "Toggle hiding shy layers in the timeline.", json!({"type":"object","properties":{"comp":{},"enabled":{"type":"boolean"}}})),
        cmd("comp.setGlobalLight", "Set Global Light", "Composition", "", "Set composition Global Light angle and altitude for layer styles.", json!({"type":"object","properties":{"comp":{},"angle":{"type":"number"},"altitude":{"type":"number"}}})),
        cmd("comp.saveFrameAs", "Save Frame As", "Composition", "Ctrl+Alt+S", "Render and save the current frame to PNG or EXR.", json!({"type":"object","required":["path"],"properties":{"comp":{},"time":{"type":"number"},"path":{"type":"string"}}})),
        cmd("comp.saveFrameAsPng", "Save Frame As PNG", "Composition", "", "Render and write a PNG still of the composition.", json!({"type":"object","required":["path"],"properties":{"comp":{},"time":{"type":"number"},"path":{"type":"string"}}})),
        cmd("comp.saveFrameAsExr", "Save Frame As OpenEXR", "Composition", "", "Render and write a 32-bit float OpenEXR still.", json!({"type":"object","required":["path"],"properties":{"comp":{},"time":{"type":"number"},"path":{"type":"string"}}})),
        cmd("comp.addToRenderQueue", "Add to Render Queue", "Composition", "Ctrl+M", "Add the active composition to the Render Queue.", json!({"type":"object","properties":{"comp":{},"path":{"type":"string"},"format":{"type":"string"}}})),
        cmd("comp.preRender", "Pre-Render Composition", "Composition", "Ctrl+Shift+M", "Queue a composition for pre-render.", json!({"type":"object","properties":{"comp":{},"path":{"type":"string"}}})),
        cmd("comp.list", "List Compositions", "Composition", "", "List all compositions in the project.", empty_schema()),
        cmd("comp.newFromSelection", "New Comp from Selection", "Composition", "", "Create a new composition containing selected layers.", json!({"type":"object","properties":{"name":{"type":"string"}}})),

        // Time (22)
        cmd("time.goto", "Go to Time", "Time", "Alt+Shift+J", "Move the Current Time Indicator (CTI) to a time in seconds.", json!({"type":"object","required":["time"],"properties":{"time":{"type":"number"}}})),
        cmd("time.gotoFrame", "Go to Frame", "Time", "", "Move the CTI to an integer frame number.", json!({"type":"object","required":["frame"],"properties":{"frame":{"type":"integer"}}})),
        cmd("time.nextFrame", "Next Frame", "Time", "PageDown", "Advance CTI by 1 frame.", empty_schema()),
        cmd("time.prevFrame", "Previous Frame", "Time", "PageUp", "Step CTI back by 1 frame.", empty_schema()),
        cmd("time.stepForward10", "Forward 10 Frames", "Time", "Shift+PageDown", "Advance CTI by 10 frames.", empty_schema()),
        cmd("time.stepBackward10", "Backward 10 Frames", "Time", "Shift+PageUp", "Step CTI back by 10 frames.", empty_schema()),
        cmd("time.start", "Go to Comp Start", "Time", "Home", "Move CTI to 0.0s.", empty_schema()),
        cmd("time.end", "Go to Comp End", "Time", "End", "Move CTI to the last frame of the comp.", empty_schema()),
        cmd("time.workAreaStart", "Go to Work Area Start", "Time", "Shift+Home", "Move CTI to the start of the work area.", empty_schema()),
        cmd("time.workAreaEnd", "Go to Work Area End", "Time", "Shift+End", "Move CTI to the end of the work area.", empty_schema()),
        cmd("time.setWorkAreaStart", "Set Work Area Start to CTI", "Time", "B", "Set work area start to the current time.", empty_schema()),
        cmd("time.setWorkAreaEnd", "Set Work Area End to CTI", "Time", "N", "Set work area end to the current time.", empty_schema()),
        cmd("time.setWorkAreaToLayer", "Set Work Area to Selected Layer", "Time", "Ctrl+Alt+B", "Fit work area to selected layer in/out points.", empty_schema()),
        cmd("time.enableTimeRemap", "Enable Time Remapping", "Time", "Ctrl+Alt+T", "Enable Time Remapping on a layer with start/end keyframes.", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("time.disableTimeRemap", "Disable Time Remapping", "Time", "", "Remove Time Remapping from a layer.", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("time.freezeFrame", "Freeze Frame", "Time", "", "Freeze a layer at the current CTI using a Hold Time Remap keyframe.", json!({"type":"object","properties":{"layer":{},"time":{"type":"number"}}})),
        cmd("time.freezeOnLastFrame", "Freeze on Last Frame", "Time", "", "Freeze layer on its final frame.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("time.reverseLayer", "Time-Reverse Layer", "Time", "Ctrl+Alt+R", "Toggle time reversal on a layer.", json!({"type":"object","properties":{"layer":{}}})),
        cmd("time.stretchLayer", "Time Stretch Layer", "Time", "", "Set time stretch percentage on a layer.", json!({"type":"object","required":["stretch"],"properties":{"layer":{},"stretch":{"type":"number"}}})),
        cmd("time.timeStretchDialog", "Time Stretch", "Time", "", "Set layer time stretch factor.", json!({"type":"object","properties":{"layer":{},"stretch":{"type":"number"}}})),
        cmd("time.nextKeyframe", "Next Visible Keyframe", "Time", "K", "Jump CTI to the next keyframe across layers.", empty_schema()),
        cmd("time.prevKeyframe", "Previous Visible Keyframe", "Time", "J", "Jump CTI to the previous keyframe across layers.", empty_schema()),

        // Marker (10)
        cmd("marker.add", "Add Marker", "Marker", "*", "Add a marker at the current time (to selected layer or comp).", json!({"type":"object","properties":{"time":{"type":"number"},"comment":{"type":"string"},"duration":{"type":"number"},"layer":{},"comp":{}}})),
        cmd("marker.addComp", "Add Comp Marker", "Marker", "Shift+*", "Add a composition-level marker.", json!({"type":"object","properties":{"time":{"type":"number"},"comment":{"type":"string"},"duration":{"type":"number"},"comp":{}}})),
        cmd("marker.addLayer", "Add Layer Marker", "Marker", "", "Add a marker on a specific layer.", json!({"type":"object","properties":{"layer":{},"time":{"type":"number"},"comment":{"type":"string"},"duration":{"type":"number"}}})),
        cmd("marker.remove", "Delete Marker", "Marker", "", "Delete a marker by index.", json!({"type":"object","required":["index"],"properties":{"index":{"type":"integer"},"layer":{},"comp":{}}})),
        cmd("marker.update", "Update Marker", "Marker", "", "Update a marker's comment or duration.", json!({"type":"object","required":["index"],"properties":{"index":{"type":"integer"},"comment":{"type":"string"},"duration":{"type":"number"},"layer":{}}})),
        cmd("marker.list", "List Markers", "Marker", "", "List markers on the active comp or a layer.", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("marker.next", "Next Marker", "Marker", "", "Jump CTI to the next composition marker.", empty_schema()),
        cmd("marker.prev", "Previous Marker", "Marker", "", "Jump CTI to the previous composition marker.", empty_schema()),
        cmd("marker.deleteAll", "Delete All Markers", "Marker", "", "Clear all markers on comp or layer.", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("marker.goto", "Go to Marker", "Marker", "", "Move CTI to a marker by index or comment name.", json!({"type":"object","properties":{"index":{"type":"integer"},"comment":{"type":"string"}}})),

        // Playback (12)
        cmd("playback.play", "Play", "Playback", "", "Start timeline playback.", empty_schema()),
        cmd("playback.stop", "Stop", "Playback", "", "Stop timeline playback.", empty_schema()),
        cmd("playback.toggle", "Play / Pause", "Playback", "Space", "Toggle timeline playback.", empty_schema()),
        cmd("playback.loop", "Loop Mode", "Playback", "", "Set playback loop mode to loop.", empty_schema()),
        cmd("playback.pingPong", "Ping-Pong Mode", "Playback", "", "Set playback loop mode to ping-pong.", empty_schema()),
        cmd("playback.playOnce", "Play Once Mode", "Playback", "", "Set playback loop mode to play once.", empty_schema()),
        cmd("playback.setSkipFrames", "Set Preview Skip Frames", "Playback", "", "Configure preview frame skip count.", json!({"type":"object","properties":{"skip":{"type":"integer"}}})),
        cmd("playback.ramPreview", "RAM Preview", "Playback", "Numpad0", "Start RAM preview playback.", empty_schema()),
        cmd("playback.audioPreview", "Audio Preview", "Playback", "Numpad.", "Preview composition audio.", empty_schema()),
        cmd("playback.muteAudio", "Mute Audio", "Playback", "", "Toggle playback audio mute.", json!({"type":"object","properties":{"muted":{"type":"boolean"}}})),
        cmd("playback.status", "Playback Status", "Playback", "", "Return playback state, current time, and audio meter levels.", empty_schema()),
        cmd("playback.setSpeed", "Set Playback Speed", "Playback", "", "Set playback speed multiplier.", json!({"type":"object","required":["speed"],"properties":{"speed":{"type":"number"}}})),

        // View (56)
        cmd("view.zoomIn", "Zoom In", "View", ".", "Zoom viewer in.", empty_schema()),
        cmd("view.zoomOut", "Zoom Out", "View", ",", "Zoom viewer out.", empty_schema()),
        cmd("view.zoomFit", "Zoom to Fit", "View", "Shift+/", "Fit composition to viewer.", empty_schema()),
        cmd("view.zoom100", "Zoom to 100%", "View", "/", "Set viewer magnification to 100%.", empty_schema()),
        cmd("view.zoom200", "Zoom to 200%", "View", "", "Set viewer magnification to 200%.", empty_schema()),
        cmd("view.zoom50", "Zoom to 50%", "View", "", "Set viewer magnification to 50%.", empty_schema()),
        cmd("view.setZoom", "Set Zoom", "View", "", "Set explicit viewer zoom (null for fit).", json!({"type":"object","properties":{"zoom":{"type":["number","null"]}}})),
        cmd("view.setPan", "Set Pan", "View", "", "Set viewer pan offset [x, y].", json!({"type":"object","required":["pan"],"properties":{"pan":{"type":"array"}}})),
        cmd("view.resetPan", "Reset Pan", "View", "", "Center viewer pan to [0, 0].", empty_schema()),
        cmd("view.toggleGrid", "Show Grid", "View", "Ctrl+'", "Toggle viewer grid overlay.", empty_schema()),
        cmd("view.toggleRulers", "Show Rulers", "View", "Ctrl+R", "Toggle viewer rulers.", empty_schema()),
        cmd("view.toggleGuides", "Show Guides", "View", "Ctrl+;", "Toggle viewer guide lines.", empty_schema()),
        cmd("view.lockGuides", "Lock Guides", "View", "Ctrl+Alt+Shift+;", "Toggle locking viewer guides.", empty_schema()),
        cmd("view.clearGuides", "Clear Guides", "View", "", "Remove all viewer guides.", empty_schema()),
        cmd("view.addGuide", "Add Guide", "View", "", "Add a horizontal or vertical guide.", json!({"type":"object","properties":{"orientation":{"type":"string"},"position":{"type":"number"},"percent":{"type":"boolean"}}})),
        cmd("view.addPercentGuide", "Add Percent Guide", "View", "", "Add a percentage-based guide.", json!({"type":"object","properties":{"orientation":{"type":"string"},"position":{"type":"number"}}})),
        cmd("view.moveGuide", "Move Guide", "View", "", "Move an existing guide by index.", json!({"type":"object","required":["index","position"],"properties":{"index":{"type":"integer"},"position":{"type":"number"}}})),
        cmd("view.removeGuide", "Remove Guide", "View", "", "Delete a guide by index.", json!({"type":"object","required":["index"],"properties":{"index":{"type":"integer"}}})),
        cmd("view.convertGuides", "Convert Guides Units", "View", "", "Convert guides between percent and pixels.", json!({"type":"object","required":["to"],"properties":{"to":{"type":"string","enum":["percent","pixels"]},"index":{"type":"integer"}}})),
        cmd("view.toggleSafeMargins", "Title/Action Safe", "View", "'", "Toggle title and action safe margins overlay.", empty_schema()),
        cmd("view.toggleTransparencyGrid", "Toggle Transparency Grid", "View", "", "Toggle checkerboard transparency background.", empty_schema()),
        cmd("view.snapping", "Toggle Layer Snapping", "View", "", "Toggle viewer snapping.", json!({"type":"object","properties":{"enabled":{"type":"boolean"}}})),
        cmd("view.snappingOptions", "Snapping Options", "View", "", "Configure extended edges and collapsed feature snapping.", json!({"type":"object","properties":{"edgesExtended":{"type":"boolean"},"collapsedFeatures":{"type":"boolean"},"toggle":{"type":"boolean"}}})),
        cmd("view.channel", "Set Viewer Channel", "View", "", "Set active color channel preview.", json!({"type":"object","required":["channel"],"properties":{"channel":{"type":"string"},"colorized":{"type":"boolean"}}})),
        cmd("view.channel.rgb", "RGB Channel", "View", "", "Show full RGB channels.", empty_schema()),
        cmd("view.channel.red", "Red Channel", "View", "Alt+1", "Show Red channel.", empty_schema()),
        cmd("view.channel.green", "Green Channel", "View", "Alt+2", "Show Green channel.", empty_schema()),
        cmd("view.channel.blue", "Blue Channel", "View", "Alt+3", "Show Blue channel.", empty_schema()),
        cmd("view.channel.alpha", "Alpha Channel", "View", "Alt+4", "Show Alpha channel.", empty_schema()),
        cmd("view.channel.redColorized", "Red Channel Colorized", "View", "Alt+Shift+1", "Show colorized Red channel.", empty_schema()),
        cmd("view.channel.greenColorized", "Green Channel Colorized", "View", "Alt+Shift+2", "Show colorized Green channel.", empty_schema()),
        cmd("view.channel.blueColorized", "Blue Channel Colorized", "View", "Alt+Shift+3", "Show colorized Blue channel.", empty_schema()),
        cmd("view.channel.rgbStraight", "RGB Straight Channel", "View", "", "Show unmatted straight RGB.", empty_schema()),
        cmd("view.exposure", "Adjust Viewer Exposure", "View", "", "Set or offset viewer exposure in stops.", json!({"type":"object","properties":{"stops":{"type":"number"},"delta":{"type":"number"}}})),
        cmd("view.resetExposure", "Reset Exposure", "View", "", "Reset viewer exposure to 0.0 stops.", empty_schema()),
        cmd("view.takeSnapshot", "Take Snapshot", "View", "Shift+F5", "Capture current frame into viewer snapshot slot.", empty_schema()),
        cmd("view.showSnapshot", "Show Snapshot", "View", "F5", "Toggle displaying the stored snapshot.", empty_schema()),
        cmd("view.fastPreviewMode", "Fast Previews Mode", "View", "", "Set fast previews quality mode.", json!({"type":"object","required":["mode"],"properties":{"mode":{"type":"string"}}})),
        cmd("view.fastPreviews.off", "Fast Previews: Off", "View", "", "Final quality rendering.", empty_schema()),
        cmd("view.fastPreviews.adaptive", "Fast Previews: Adaptive Resolution", "View", "", "Adaptive resolution fast preview.", empty_schema()),
        cmd("view.fastPreviews.draft", "Fast Previews: Draft", "View", "", "Draft quality fast preview.", empty_schema()),
        cmd("view.fastPreviews.fastDraft", "Fast Previews: Fast Draft", "View", "", "Fast draft 3D preview.", empty_schema()),
        cmd("view.fastPreviews.wireframe", "Fast Previews: Wireframe", "View", "", "Wireframe preview mode.", empty_schema()),
        cmd("view.res.full", "Resolution: Full", "View", "Ctrl+J", "Set composition render resolution to Full (1.0).", empty_schema()),
        cmd("view.res.half", "Resolution: Half", "View", "Ctrl+Shift+J", "Set composition render resolution to Half (0.5).", empty_schema()),
        cmd("view.res.third", "Resolution: Third", "View", "", "Set composition render resolution to Third (0.333).", empty_schema()),
        cmd("view.res.quarter", "Resolution: Quarter", "View", "Ctrl+Alt+Shift+J", "Set composition render resolution to Quarter (0.25).", empty_schema()),
        cmd("view.res.auto", "Resolution: Auto", "View", "", "Set composition render resolution to Auto.", empty_schema()),
        cmd("view.res.custom", "Resolution: Custom", "View", "", "Set custom resolution downsample factor.", json!({"type":"object","required":["factor"],"properties":{"factor":{"type":"number"}}})),
        cmd("view.setRegionOfInterest", "Set Region of Interest", "View", "", "Set viewer Region of Interest [x, y, w, h].", json!({"type":"object","required":["rect"],"properties":{"rect":{"type":"array"}}})),
        cmd("view.clearRegionOfInterest", "Clear Region of Interest", "View", "", "Clear Region of Interest.", empty_schema()),
        cmd("view.layout", "Set View Layout", "View", "", "Set 1-, 2-, or 4-view layout.", json!({"type":"object","required":["views"],"properties":{"views":{"type":"integer","enum":[1,2,4]}}})),
        cmd("view.activatePane", "Activate 3D Pane", "View", "", "Set active 3D viewport pane (0..3).", json!({"type":"object","required":["position"],"properties":{"position":{"type":"integer"}}})),
        cmd("view.setPaneView", "Set Pane 3D View", "View", "", "Assign camera view to a pane.", json!({"type":"object","required":["view"],"properties":{"position":{"type":"integer"},"pane":{"type":"integer"},"view":{"type":"string"}}})),
        cmd("view.get3D", "Get 3D Viewport State", "View", "", "Return active 3D view layout, activePosition, and pane views.", empty_schema()),
        cmd("view.cameraView", "Set Active Camera View", "View", "", "Switch 3D camera view (ActiveCamera, Front, Left, Top, Back, Right, Bottom, Custom1..3).", json!({"type":"object","required":["view"],"properties":{"view":{"type":"string"}}})),
        cmd("view.toggleWireframes", "Toggle Wireframe Overlays", "View", "", "Toggle 3D/2D wireframe rendering.", empty_schema()),

        // Window & Docking (37)
        cmd("window.workspace", "Switch Workspace", "Window", "", "Switch active UI workspace by name.", json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}})),
        cmd("window.resetWorkspace", "Reset Workspace", "Window", "", "Reset current workspace to saved layout.", empty_schema()),
        cmd("window.saveWorkspace", "Save Workspace", "Window", "", "Save changes to current workspace.", empty_schema()),
        cmd("window.saveWorkspaceAs", "Save Workspace As", "Window", "", "Save current layout as a new named workspace.", json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}})),
        cmd("window.editWorkspaces", "Edit Workspaces", "Window", "", "Rename or delete named workspaces.", json!({"type":"object","properties":{"rename":{"type":"array"},"delete":{"type":"string"}}})),
        cmd("window.dockAction", "Dock Action", "Window", "", "Apply a docking transaction action.", json!({"type":"object","required":["action"],"properties":{"action":{"type":"object"}}})),
        cmd("window.dockPanel", "Dock Panel", "Window", "", "Dock a panel into a target zone.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"anchor":{"type":"string"},"zone":{"type":"string"}}})),
        cmd("window.floatPanel", "Float Panel", "Window", "", "Float a panel in a floating rectangle.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"rect":{"type":"array"}}})),
        cmd("window.closePanel", "Close Panel", "Window", "", "Close a panel.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"}}})),
        cmd("window.panelWindow", "Toggle Panel Native Window", "Window", "", "Move panel between main window and floating window.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"window":{"type":"boolean"}}})),
        cmd("window.panel.move", "Move Panel", "Window", "", "Move a panel to another dock anchor.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"anchor":{"type":"string"},"zone":{"type":"string"}}})),
        cmd("window.panel.float", "Float Panel Window", "Window", "", "Float a panel.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"x":{"type":"number"},"y":{"type":"number"},"width":{"type":"number"},"height":{"type":"number"}}})),
        cmd("window.panel.dock", "Dock Panel Window", "Window", "", "Dock a floating panel.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"anchor":{"type":"string"},"zone":{"type":"string"}}})),
        cmd("window.panel.activate", "Activate Panel", "Window", "", "Bring a panel to focus (reopening if closed).", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"}}})),
        cmd("window.panel.close", "Close Panel", "Window", "", "Close a panel by name.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"}}})),
        cmd("window.panel.closeGroup", "Close Panel Group", "Window", "", "Close a tab group.", json!({"type":"object","properties":{"panel":{"type":"string"}}})),
        cmd("window.panel.closeOthers", "Close Other Panels", "Window", "", "Close all panels except the specified one.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"}}})),
        cmd("window.panel.minimize", "Minimize Panel", "Window", "", "Toggle minimized panel state.", json!({"type":"object","properties":{"panel":{"type":"string"},"minimized":{"type":"boolean"}}})),
        cmd("window.panel.iconic", "Iconic Panel Mode", "Window", "", "Toggle iconic collapsed panel state.", json!({"type":"object","properties":{"panel":{"type":"string"},"iconic":{"type":"boolean"}}})),
        cmd("window.panel.window", "Panel Window", "Window", "", "Toggle standalone window for panel.", json!({"type":"object","required":["panel"],"properties":{"panel":{"type":"string"},"native":{"type":"boolean"}}})),
        cmd("window.panel.layout", "Panel Layout Action", "Window", "", "Execute layout action on panel tree.", json!({"type":"object","required":["action"],"properties":{"action":{"type":"object"}}})),
        cmd("window.theme", "Set UI Theme", "Window", "", "Switch UI palette (Dark, Medium, Gray, Light).", json!({"type":"object","required":["theme"],"properties":{"theme":{"type":"string"}}})),

        // Timeline & Flowchart (44)
        cmd("timeline.column", "Toggle Timeline Column", "Timeline", "", "Show or hide a timeline column.", json!({"type":"object","required":["column"],"properties":{"column":{"type":"string"},"visible":{"type":"boolean"}}})),
        cmd("timeline.columnWidth", "Timeline Column Width", "Timeline", "", "Get or set width of a timeline column.", json!({"type":"object","required":["column"],"properties":{"column":{"type":"string"},"width":{"type":"number"}}})),
        cmd("timeline.moveColumn", "Reorder Timeline Column", "Timeline", "", "Move a timeline column before another.", json!({"type":"object","required":["column"],"properties":{"column":{"type":"string"},"before":{"type":"string"}}})),
        cmd("timeline.sourceName", "Toggle Layer/Source Name", "Timeline", "", "Toggle showing layer name vs source name.", json!({"type":"object","properties":{"value":{"type":"boolean"}}})),
        cmd("timeline.search", "Timeline Search", "Timeline", "Ctrl+F", "Filter timeline properties by query.", json!({"type":"object","properties":{"query":{"type":"string"}}})),
        cmd("timeline.twirlSelected", "Twirl Selected Layers", "Timeline", "Ctrl+`", "Toggle expanded state on selected layers.", empty_schema()),
        cmd("timeline.collapseAll", "Collapse All Layers", "Timeline", "", "Collapse all expanded layers in timeline.", empty_schema()),
        cmd("timeline.toggleGraphEditor", "Toggle Graph Editor", "Timeline", "Shift+F3", "Open or close the Keyframe Graph Editor.", empty_schema()),
        cmd("timeline.graphMode", "Set Graph Editor Mode", "Timeline", "", "Switch between Speed Graph and Value Graph.", json!({"type":"object","required":["mode"],"properties":{"mode":{"type":"string","enum":["speed","value"]}}})),
        cmd("timeline.zoomIn", "Timeline Zoom In", "Timeline", "=", "Zoom timeline time ruler in.", empty_schema()),
        cmd("timeline.zoomOut", "Timeline Zoom Out", "Timeline", "-", "Zoom timeline time ruler out.", empty_schema()),
        cmd("timeline.zoomFit", "Timeline Zoom to Fit", "Timeline", ";", "Fit composition duration in timeline.", empty_schema()),
        cmd("flowchart.graph", "Flowchart Graph", "Flowchart", "", "Return directed dependency graph {nodes, edges} for a composition.", json!({"type":"object","properties":{"comp":{}}})),
        cmd("flowchart.options", "Flowchart Options", "Flowchart", "", "Configure flowchart visibility options and layout direction.", json!({"type":"object","properties":{"layers":{"type":"boolean"},"effects":{"type":"boolean"},"solids":{"type":"boolean"},"direction":{"type":"string"}}})),
    ];

    // Window panel shortcuts (15)
    for panel in [
        "Project", "Composition", "Timeline", "EffectControls", "EffectsPresets",
        "RenderQueue", "Preview", "Character", "Paragraph", "Align",
        "Audio", "Info", "Flowchart", "Console", "Progress",
    ] {
        list.push(cmd(
            &format!("window.panel.{panel}"),
            &format!("Show {panel} Panel"),
            "Window",
            "",
            &format!("Open and focus the {panel} panel."),
            empty_schema(),
        ));
    }

    // Timeline reveal & quick-keyframe commands (30)
    for (kind, sc) in [
        ("position", "P"), ("scale", "S"), ("rotation", "R"), ("opacity", "T"), ("anchor", "A"),
        ("effects", "E"), ("masks", "M"), ("feather", "F"), ("levels", "L"), ("animated", "U"),
        ("maskPath", "MM"), ("maskOpacity", "TT"), ("timeRemap", "RR"), ("expressions", "EE"),
        ("material", "AA"), ("paint", "PP"), ("selected", "SS"), ("missingEffects", ""), ("waveform", "LL"),
    ] {
        list.push(cmd(
            &format!("timeline.reveal.{kind}"),
            &format!("Reveal {kind}"),
            "Timeline",
            sc,
            &format!("Reveal {kind} properties on selected layers."),
            empty_schema(),
        ));
    }
    for kind in ["position", "scale", "rotation", "opacity", "anchor"] {
        list.push(cmd(
            &format!("timeline.revealAdd.{kind}"),
            &format!("Add-Reveal {kind}"),
            "Timeline",
            "",
            &format!("Additively reveal {kind} properties."),
            empty_schema(),
        ));
        list.push(cmd(
            &format!("timeline.keyAt.{kind}"),
            &format!("Add Keyframe at CTI ({kind})"),
            "Timeline",
            "",
            &format!("Add a keyframe on {kind} at the current time indicator."),
            json!({"type":"object","properties":{"layer":{},"time":{"type":"number"}}}),
        ));
    }

    // Tools (25)
    for (id, label, sc) in [
        ("tool.select", "Selection Tool", "V"),
        ("tool.hand", "Hand Tool", "H"),
        ("tool.zoom", "Zoom Tool", "Z"),
        ("tool.rotate", "Rotation Tool", "W"),
        ("tool.camera", "Cycle Camera Tools", "C"),
        ("tool.orbit", "Orbit Camera Tool", "1"),
        ("tool.panCamera", "Pan Camera Tool", "2"),
        ("tool.dolly", "Dolly Camera Tool", "3"),
        ("tool.panBehind", "Pan Behind (Anchor Point) Tool", "Y"),
        ("tool.rect", "Rectangle / Shape Tool", "Q"),
        ("tool.pen", "Pen Tool", "G"),
        ("tool.type", "Horizontal Type Tool", "Ctrl+T"),
        ("tool.brush", "Brush Tool", "Ctrl+B"),
        ("tool.clone", "Clone Stamp Tool", ""),
        ("tool.eraser", "Eraser Tool", ""),
        ("tool.rotoBrush", "Roto Brush Tool", "Alt+W"),
        ("tool.puppet", "Puppet Position Pin Tool", "Ctrl+P"),
        ("tool.Orbit", "Orbit Around Cursor", ""),
        ("tool.OrbitScene", "Orbit Around Scene", ""),
        ("tool.OrbitTarget", "Orbit Around Point of Interest", ""),
        ("tool.PanCamera", "Pan Under Cursor", ""),
        ("tool.PanTarget", "Pan Camera & POI", ""),
        ("tool.Dolly", "Dolly Towards Cursor", ""),
        ("tool.DollyToCursor", "Dolly To Cursor", ""),
        ("tool.DollyTarget", "Dolly Towards POI", ""),
    ] {
        list.push(cmd(id, label, "Tools", sc, label, empty_schema()));
    }

    list
}

pub fn dispatch(
    session: &mut StudioSession,
    id: &str,
    p: &Map<String, Value>,
) -> Option<Result<Value, String>> {
    // Handle dynamic prefix groups first
    if let Some(panel) = id.strip_prefix("window.panel.")
        && !matches!(
            panel,
            "move" | "float" | "dock" | "activate" | "close" | "closeGroup" | "closeOthers" | "minimize" | "iconic" | "window" | "layout"
        )
    {
        if !session.ui_state.open_panels.iter().any(|x| x == panel) {
            session.ui_state.open_panels.push(panel.to_string());
        }
        return Some(Ok(json!({ "panel": panel, "open": true })));
    }
    if let Some(kind) = id.strip_prefix("timeline.reveal.") {
        return Some(Ok(json!({ "revealed": kind, "additive": false })));
    }
    if let Some(kind) = id.strip_prefix("timeline.revealAdd.") {
        return Some(Ok(json!({ "revealed": kind, "additive": true })));
    }
    if let Some(kind) = id.strip_prefix("timeline.keyAt.") {
        return Some((|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
            let t = get_f64(p, "time").unwrap_or(session.current_time);
            let prop_name = match kind {
                "anchor" => "Transform.Anchor Point",
                "position" => "Transform.Position",
                "scale" => "Transform.Scale",
                "rotation" => "Transform.Rotation",
                "opacity" => "Transform.Opacity",
                _ => return Err(format!("Unknown transform property '{kind}'")),
            };
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("Comp not found")?;
            let layer = comp.layer_by_id_mut(uid).ok_or("Layer not found")?;
            let prop = layer.property_by_path_mut(prop_name).ok_or("Property not found")?;
            let val = prop.eval_at(t);
            let idx = prop.add_keyframe(t, val);
            Ok(json!({ "layer": uid, "property": prop_name, "time": t, "keyIndex": idx }))
        })());
    }
    if let Some(tool) = id.strip_prefix("tool.") {
        session.ui_state.active_tool = tool.to_string();
        return Some(Ok(json!({ "tool": tool })));
    }

    let res = match id {
        // ---- COMP ----
        "comp.new" => (|| {
            let name = get_str(p, "name").unwrap_or("Comp 1").to_string();
            let width = get_u64(p, "width").unwrap_or(1920).clamp(1, 16384) as u32;
            let height = get_u64(p, "height").unwrap_or(1080).clamp(1, 16384) as u32;
            let fps = get_f64(p, "fps").unwrap_or(30.0).clamp(1.0, 240.0);
            let duration = get_f64(p, "duration").unwrap_or(10.0).max(0.01);
            let comp_id = session.project.create_comp(name.clone(), width, height, FrameRate::from_f64(fps), duration);
            if let Some(bg) = p.get("bgColor") {
                let col = parse_color(bg)?;
                if let Some(c) = session.project.comp_by_id_mut(comp_id) {
                    c.bg_color = col;
                }
            }
            session.project.active_comp_id = Some(comp_id);
            Ok(json!({ "id": comp_id, "name": name, "width": width, "height": height, "fps": fps, "duration": duration }))
        })(),
        "comp.info" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id(cid).ok_or("Composition not found")?;
            Ok(json!({
                "id": c.id,
                "name": c.name,
                "width": c.width,
                "height": c.height,
                "pixelAspect": c.pixel_aspect,
                "fps": c.frame_rate.as_f64(),
                "duration": c.duration,
                "totalFrames": c.total_frames(),
                "bgColor": c.bg_color,
                "workAreaStart": c.work_area_start,
                "workAreaDuration": c.work_area_duration,
                "shutterAngle": c.shutter_angle,
                "shutterPhase": c.shutter_phase,
                "motionBlurEnabled": c.motion_blur_enabled,
                "draft3d": c.draft_3d,
                "hideShyLayers": c.hide_shy_layers,
                "globalLight": { "angle": c.global_light.angle, "altitude": c.global_light.altitude },
                "layerCount": c.layers.len(),
                "markerCount": c.markers.len(),
            }))
        })(),
        "comp.settings" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Composition not found")?;
            if let Some(name) = get_str(p, "name") { c.name = name.to_string(); }
            if let Some(w) = get_u64(p, "width") { c.width = w.clamp(1, 16384) as u32; }
            if let Some(h) = get_u64(p, "height") { c.height = h.clamp(1, 16384) as u32; }
            if let Some(fps) = get_f64(p, "fps") { c.frame_rate = FrameRate::from_f64(fps.clamp(1.0, 240.0)); }
            if let Some(dur) = get_f64(p, "duration") {
                c.duration = dur.max(0.01);
                c.work_area_duration = c.work_area_duration.min(c.duration);
            }
            if let Some(bg) = p.get("bgColor") { c.bg_color = parse_color(bg)?; }
            Ok(json!({ "id": c.id, "name": c.name, "width": c.width, "height": c.height, "fps": c.frame_rate.as_f64(), "duration": c.duration }))
        })(),
        "comp.duplicate" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let mut copy = session.project.comp_by_id(cid).cloned().ok_or("Composition not found")?;
            let new_id = session.project.alloc_uid();
            copy.id = new_id;
            copy.name = format!("{} 2", copy.name);
            let name = copy.name.clone();
            session.project.add_comp(copy);
            Ok(json!({ "id": new_id, "name": name }))
        })(),
        "comp.delete" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            session.project.remove_item(cid).ok_or("Composition not found")?;
            Ok(json!({ "deleted": cid }))
        })(),
        "comp.rename" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let name = get_str(p, "name").ok_or("comp.rename requires 'name'")?.to_string();
            let c = session.project.comp_by_id_mut(cid).ok_or("Composition not found")?;
            c.name = name.clone();
            Ok(json!({ "id": cid, "name": name }))
        })(),
        "comp.setActive" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            session.project.active_comp_id = Some(cid);
            Ok(json!({ "activeCompId": cid }))
        })(),
        "comp.setSize" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let w = get_u64(p, "width").ok_or("Requires 'width'")?.clamp(1, 16384) as u32;
            let h = get_u64(p, "height").ok_or("Requires 'height'")?.clamp(1, 16384) as u32;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.width = w;
            c.height = h;
            Ok(json!({ "id": cid, "width": w, "height": h }))
        })(),
        "comp.setDuration" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let dur = get_f64(p, "duration").ok_or("Requires 'duration'")?.max(0.01);
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.duration = dur;
            Ok(json!({ "id": cid, "duration": dur }))
        })(),
        "comp.setFrameRate" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let fps = get_f64(p, "fps").ok_or("Requires 'fps'")?.clamp(1.0, 240.0);
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.frame_rate = FrameRate::from_f64(fps);
            Ok(json!({ "id": cid, "fps": fps }))
        })(),
        "comp.setBgColor" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let col = parse_color(p.get("color").ok_or("Requires 'color'")?)?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.bg_color = col;
            Ok(json!({ "id": cid, "bgColor": col }))
        })(),
        "comp.setWorkArea" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            if let Some(s) = get_f64(p, "start") {
                c.work_area_start = s.clamp(0.0, c.duration);
            }
            if let Some(d) = get_f64(p, "duration") {
                c.work_area_duration = d.clamp(0.01, (c.duration - c.work_area_start).max(0.01));
            } else if let Some(e) = get_f64(p, "end") {
                c.work_area_duration = (e - c.work_area_start).clamp(0.01, c.duration);
            }
            Ok(json!({ "workAreaStart": c.work_area_start, "workAreaDuration": c.work_area_duration }))
        })(),
        "comp.trimToWorkArea" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let shift = c.work_area_start;
            let new_dur = c.work_area_duration.max(0.01);
            for l in &mut c.layers {
                l.start_time -= shift;
                l.in_point = (l.in_point - shift).max(0.0);
                l.out_point = (l.out_point - shift).min(new_dur);
            }
            c.work_area_start = 0.0;
            c.duration = new_dur;
            c.work_area_duration = new_dur;
            Ok(json!({ "duration": new_dur }))
        })(),
        "comp.cropToRegionOfInterest" => (|| {
            let roi = session.ui_state.region_of_interest.ok_or("No Region of Interest set")?;
            let cid = session.resolve_comp_id(None)?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.width = (roi[2].round() as u32).max(1);
            c.height = (roi[3].round() as u32).max(1);
            session.ui_state.region_of_interest = None;
            Ok(json!({ "width": c.width, "height": c.height }))
        })(),
        "comp.setShutterAngle" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let angle = get_f64(p, "angle").ok_or("Requires 'angle'")?.clamp(0.0, 720.0);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.shutter_angle = angle;
            Ok(json!({ "shutterAngle": angle }))
        })(),
        "comp.setShutterPhase" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let phase = get_f64(p, "phase").ok_or("Requires 'phase'")?.clamp(-360.0, 360.0);
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.shutter_phase = phase;
            Ok(json!({ "shutterPhase": phase }))
        })(),
        "comp.setMotionBlurSamples" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let samples = get_u64(p, "samples").ok_or("Requires 'samples'")?.clamp(2, 64) as u32;
            session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.motion_blur_samples = samples;
            Ok(json!({ "motionBlurSamples": samples }))
        })(),
        "comp.toggleMotionBlur" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.motion_blur_enabled = get_bool(p, "enabled").unwrap_or(!c.motion_blur_enabled);
            Ok(json!({ "motionBlurEnabled": c.motion_blur_enabled }))
        })(),
        "comp.toggleDraft3d" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.draft_3d = get_bool(p, "enabled").unwrap_or(!c.draft_3d);
            Ok(json!({ "draft3d": c.draft_3d }))
        })(),
        "comp.toggleHideShy" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.hide_shy_layers = get_bool(p, "enabled").unwrap_or(!c.hide_shy_layers);
            Ok(json!({ "hideShyLayers": c.hide_shy_layers }))
        })(),
        "comp.setGlobalLight" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            if let Some(a) = get_f64(p, "angle") { c.global_light.angle = a; }
            if let Some(alt) = get_f64(p, "altitude") { c.global_light.altitude = alt.clamp(0.0, 90.0); }
            Ok(json!({ "angle": c.global_light.angle, "altitude": c.global_light.altitude }))
        })(),
        "comp.saveFrameAs" | "comp.saveFrameAsPng" | "comp.saveFrameAsExr" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let time = get_f64(p, "time").unwrap_or(session.current_time);
            let path = get_str(p, "path").ok_or("Requires 'path'")?;
            let frame = session.render_frame_at(cid, time, &crate::compositor::RenderOptions::default())?;
            let is_exr = id == "comp.saveFrameAsExr" || path.to_ascii_lowercase().ends_with(".exr");
            let bytes = if is_exr {
                write_exr_frame(&frame, &ExrWriteOptions::default())?
            } else {
                encode_png(&frame.color)?
            };
            let written = session.io.write_bytes(path, &bytes)?;
            Ok(json!({ "path": written.display().to_string(), "width": frame.width(), "height": frame.height(), "bytes": bytes.len() }))
        })(),
        "comp.addToRenderQueue" | "comp.preRender" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let comp_name = session.project.comp_by_id(cid).ok_or("Comp not found")?.name.clone();
            let fmt = get_str(p, "format")
                .and_then(OutputFormat::from_name)
                .unwrap_or(OutputFormat::H264Mp4);
            let out_path = if let Some(s) = get_str(p, "path") {
                session.io.check_write(s)?
            } else {
                if session.io.is_confined() && session.project.file_path.is_none() {
                    return Err(format!("{id} without an output path requires a saved project while confined"));
                }
                let default_name = format!("{}.{}", comp_name.replace(' ', "_"), fmt.extension());
                let protected = session.project.protected_source_paths();
                let reserved: Vec<std::path::PathBuf> = session
                    .project
                    .render_queue
                    .iter()
                    .flat_map(|item| item.output_modules.iter().map(|m| m.output_path.clone()))
                    .collect();
                crate::render_queue::next_available_output_path(
                    &session.io.default_output(&default_name),
                    &protected,
                    &reserved,
                    None,
                )
            };
            let rq_id = session.project.alloc_uid();
            let mut item = RenderQueueItem::new(rq_id, cid, out_path.clone(), fmt);
            if id == "comp.preRender" {
                item.output_modules[0].post_render_action = crate::model::PostRenderAction::ImportAndReplaceUsage;
            }
            session.project.render_queue.push(item);
            Ok(json!({ "id": rq_id, "compId": cid, "outputPath": out_path.display().to_string(), "format": fmt.name() }))
        })(),
        "comp.list" => {
            let comps: Vec<Value> = session
                .project
                .comps()
                .map(|c| json!({ "id": c.id, "name": c.name, "width": c.width, "height": c.height, "fps": c.frame_rate.as_f64(), "duration": c.duration, "layers": c.layers.len() }))
                .collect();
            Ok(json!({ "comps": comps, "count": comps.len() }))
        }
        "comp.newFromSelection" => (|| {
            let src_id = session.resolve_comp_id(None)?;
            let src = session.project.comp_by_id(src_id).cloned().ok_or("No active comp")?;
            let layers: Vec<_> = src.layers.into_iter().filter(|l| session.selected_layers.contains(&l.uid)).collect();
            let new_id = session.project.alloc_uid();
            let name = get_str(p, "name").unwrap_or("Pre-comp 1").to_string();
            let mut new_comp = Comp::new(new_id, name.clone(), src.width, src.height, src.frame_rate, src.duration);
            new_comp.layers = layers;
            session.project.add_comp(new_comp);
            session.project.active_comp_id = Some(new_id);
            Ok(json!({ "id": new_id, "name": name }))
        })(),

        // ---- TIME ----
        "time.goto" => (|| {
            let t = get_f64(p, "time").ok_or("time.goto requires 'time'")?;
            let max_t = session.active_comp().map(|c| c.duration).unwrap_or(10.0);
            session.current_time = t.clamp(0.0, max_t);
            Ok(json!({ "time": session.current_time }))
        })(),
        "time.gotoFrame" => (|| {
            let frame = get_f64(p, "frame").ok_or("time.gotoFrame requires 'frame'")?;
            let (fps, dur) = session.active_comp().map(|c| (c.frame_rate.as_f64(), c.duration)).unwrap_or((30.0, 10.0));
            session.current_time = (frame / fps).clamp(0.0, dur);
            Ok(json!({ "time": session.current_time, "frame": frame as i64 }))
        })(),
        "time.nextFrame" => step_frames(session, 1.0),
        "time.prevFrame" => step_frames(session, -1.0),
        "time.stepForward10" => step_frames(session, 10.0),
        "time.stepBackward10" => step_frames(session, -10.0),
        "time.start" => {
            session.current_time = 0.0;
            Ok(json!({ "time": 0.0 }))
        }
        "time.end" => {
            let dur = session.active_comp().map(|c| c.duration).unwrap_or(0.0);
            session.current_time = dur;
            Ok(json!({ "time": dur }))
        }
        "time.workAreaStart" => {
            let ws = session.active_comp().map(|c| c.work_area_start).unwrap_or(0.0);
            session.current_time = ws;
            Ok(json!({ "time": ws }))
        }
        "time.workAreaEnd" => {
            let we = session.active_comp().map(|c| c.work_area_start + c.work_area_duration).unwrap_or(0.0);
            session.current_time = we;
            Ok(json!({ "time": we }))
        }
        "time.setWorkAreaStart" => (|| {
            let t = session.current_time;
            let c = session.active_comp_mut().ok_or("No active comp")?;
            let end = (c.work_area_start + c.work_area_duration).max(t + 0.05);
            c.work_area_start = t;
            c.work_area_duration = (end - t).max(0.05);
            Ok(json!({ "workAreaStart": c.work_area_start, "workAreaDuration": c.work_area_duration }))
        })(),
        "time.setWorkAreaEnd" => (|| {
            let t = session.current_time;
            let c = session.active_comp_mut().ok_or("No active comp")?;
            c.work_area_duration = (t - c.work_area_start).max(0.05);
            Ok(json!({ "workAreaStart": c.work_area_start, "workAreaDuration": c.work_area_duration }))
        })(),
        "time.setWorkAreaToLayer" => (|| {
            let cid = session.resolve_comp_id(None)?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let (in_p, out_p) = c.layer_by_id(uid).map(|l| (l.in_point, l.out_point)).ok_or("Layer not found")?;
            c.work_area_start = in_p.max(0.0);
            c.work_area_duration = (out_p - in_p).max(0.05);
            Ok(json!({ "workAreaStart": c.work_area_start, "workAreaDuration": c.work_area_duration }))
        })(),
        "time.enableTimeRemap" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let prop_uid = session.project.alloc_uid();
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let l = c.layer_by_id_mut(uid).ok_or("Layer not found")?;
            let mut remap = Property::new(prop_uid, "Time Remap", "ADBE Time Remapping", PropValue::Scalar(0.0));
            remap.add_keyframe(l.in_point, PropValue::Scalar(0.0));
            remap.add_keyframe(l.out_point, PropValue::Scalar((l.out_point - l.in_point).max(0.0)));
            l.time_remap = Some(remap);
            Ok(json!({ "layer": uid, "timeRemapEnabled": true }))
        })(),
        "time.disableTimeRemap" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            c.layer_by_id_mut(uid).ok_or("Layer not found")?.time_remap = None;
            Ok(json!({ "layer": uid, "timeRemapEnabled": false }))
        })(),
        "time.freezeFrame" | "time.freezeOnLastFrame" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let prop_uid = session.project.alloc_uid();
            let t = get_f64(p, "time").unwrap_or(session.current_time);
            let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
            let l = c.layer_by_id_mut(uid).ok_or("Layer not found")?;
            let hold_val = if id == "time.freezeOnLastFrame" {
                (l.out_point - l.in_point).max(0.0)
            } else {
                l.source_time_at(t).max(0.0)
            };
            let mut remap = Property::new(prop_uid, "Time Remap", "ADBE Time Remapping", PropValue::Scalar(hold_val));
            let kidx = remap.add_keyframe(t, PropValue::Scalar(hold_val));
            remap.toggle_hold(kidx);
            l.time_remap = Some(remap);
            Ok(json!({ "layer": uid, "frozenAt": hold_val }))
        })(),
        "time.reverseLayer" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            l.time_reversed = !l.time_reversed;
            Ok(json!({ "layer": uid, "timeReversed": l.time_reversed }))
        })(),
        "time.stretchLayer" | "time.timeStretchDialog" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
            let stretch = get_f64(p, "stretch").unwrap_or(100.0);
            let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
            l.time_stretch = stretch;
            Ok(json!({ "layer": uid, "timeStretch": stretch }))
        })(),
        "time.nextKeyframe" | "time.prevKeyframe" => {
            let forward = id == "time.nextKeyframe";
            let mut times = Vec::new();
            if let Some(c) = session.active_comp() {
                for l in &c.layers {
                    for prop in [&l.transform.anchor_point, &l.transform.position, &l.transform.scale, &l.transform.z_rotation, &l.transform.opacity] {
                        for k in &prop.keyframes {
                            times.push(k.time);
                        }
                    }
                }
            }
            times.sort_by(|a, b| a.total_cmp(b));
            if forward {
                if let Some(&nt) = times.iter().find(|&&t| t > session.current_time + 1e-4) {
                    session.current_time = nt;
                }
            } else if let Some(&pt) = times.iter().rev().find(|&&t| t < session.current_time - 1e-4) {
                session.current_time = pt;
            }
            Ok(json!({ "time": session.current_time }))
        }

        // ---- MARKERS ----
        "marker.add" | "marker.addComp" | "marker.addLayer" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let t = get_f64(p, "time").unwrap_or(session.current_time);
            let comment = get_str(p, "comment").unwrap_or("").to_string();
            let duration = get_f64(p, "duration").unwrap_or(0.0).max(0.0);
            let mut m = Marker::new(t, comment.clone());
            m.duration = duration;
            if id == "marker.addLayer" || (id == "marker.add" && p.contains_key("layer")) {
                let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
                let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
                l.markers.push(m);
                Ok(json!({ "target": "layer", "layer": uid, "time": t, "comment": comment }))
            } else {
                session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.markers.push(m);
                Ok(json!({ "target": "comp", "compId": cid, "time": t, "comment": comment }))
            }
        })(),
        "marker.remove" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let idx = get_usize(p, "index").ok_or("marker.remove requires 'index'")?;
            if p.contains_key("layer") {
                let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
                let l = session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?;
                if idx >= l.markers.len() { return Err("Marker index out of range".to_string()); }
                l.markers.remove(idx);
            } else {
                let c = session.project.comp_by_id_mut(cid).ok_or("Comp not found")?;
                if idx >= c.markers.len() { return Err("Marker index out of range".to_string()); }
                c.markers.remove(idx);
            }
            Ok(json!({ "removed": idx }))
        })(),
        "marker.update" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let idx = get_usize(p, "index").ok_or("marker.update requires 'index'")?;
            let m = if p.contains_key("layer") {
                let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
                session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).and_then(|l| l.markers.get_mut(idx))
            } else {
                session.project.comp_by_id_mut(cid).and_then(|c| c.markers.get_mut(idx))
            }.ok_or("Marker not found")?;
            if let Some(c) = get_str(p, "comment") { m.comment = c.to_string(); }
            if let Some(d) = get_f64(p, "duration") { m.duration = d.max(0.0); }
            Ok(json!({ "index": idx, "comment": m.comment, "duration": m.duration }))
        })(),
        "marker.list" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            let markers: Vec<Value> = if p.contains_key("layer") {
                let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
                let l = session.project.comp_by_id(cid).and_then(|c| c.layer_by_id(uid)).ok_or("Layer not found")?;
                l.markers.iter().enumerate().map(|(i, m)| json!({"index": i, "time": m.time, "duration": m.duration, "comment": m.comment})).collect()
            } else {
                let c = session.project.comp_by_id(cid).ok_or("Comp not found")?;
                c.markers.iter().enumerate().map(|(i, m)| json!({"index": i, "time": m.time, "duration": m.duration, "comment": m.comment})).collect()
            };
            Ok(json!({ "markers": markers, "count": markers.len() }))
        })(),
        "marker.next" => {
            if let Some(c) = session.active_comp()
                && let Some(m) = c.markers.iter().filter(|m| m.time > session.current_time + 1e-4).min_by(|a, b| a.time.total_cmp(&b.time))
            {
                session.current_time = m.time;
            }
            Ok(json!({ "time": session.current_time }))
        }
        "marker.prev" => {
            if let Some(c) = session.active_comp()
                && let Some(m) = c.markers.iter().filter(|m| m.time < session.current_time - 1e-4).max_by(|a, b| a.time.total_cmp(&b.time))
            {
                session.current_time = m.time;
            }
            Ok(json!({ "time": session.current_time }))
        }
        "marker.deleteAll" => (|| {
            let cid = session.resolve_comp_id(p.get("comp"))?;
            if p.contains_key("layer") {
                let uid = session.resolve_layer_uid(cid, p.get("layer"))?;
                session.project.comp_by_id_mut(cid).and_then(|c| c.layer_by_id_mut(uid)).ok_or("Layer not found")?.markers.clear();
            } else {
                session.project.comp_by_id_mut(cid).ok_or("Comp not found")?.markers.clear();
            }
            Ok(json!({ "cleared": true }))
        })(),
        "marker.goto" => (|| {
            let c = session.active_comp().ok_or("No active comp")?;
            let m = if let Some(idx) = get_usize(p, "index") {
                c.markers.get(idx)
            } else if let Some(name) = get_str(p, "comment") {
                c.markers.iter().find(|m| m.comment.eq_ignore_ascii_case(name))
            } else {
                c.markers.first()
            }.ok_or("Marker not found")?;
            let t = m.time;
            session.current_time = t;
            Ok(json!({ "time": t }))
        })(),

        // ---- PLAYBACK ----
        "playback.play" | "playback.ramPreview" => {
            session.playing = true;
            Ok(json!({ "playing": true, "time": session.current_time }))
        }
        "playback.stop" => {
            session.playing = false;
            Ok(json!({ "playing": false, "time": session.current_time }))
        }
        "playback.toggle" => {
            session.playing = !session.playing;
            Ok(json!({ "playing": session.playing, "time": session.current_time }))
        }
        "playback.loop" => { session.ui_state.playback_loop = "loop".to_string(); Ok(json!({ "mode": "loop" })) }
        "playback.pingPong" => { session.ui_state.playback_loop = "pingPong".to_string(); Ok(json!({ "mode": "pingPong" })) }
        "playback.playOnce" => { session.ui_state.playback_loop = "once".to_string(); Ok(json!({ "mode": "once" })) }
        "playback.setSkipFrames" => Ok(json!({ "skip": get_u64(p, "skip").unwrap_or(0) })),
        "playback.audioPreview" => Ok(json!({ "audio": true, "levelsDb": session.last_audio_levels_db })),
        "playback.muteAudio" => {
            session.ui_state.audio_muted = get_bool(p, "muted").unwrap_or(!session.ui_state.audio_muted);
            Ok(json!({ "muted": session.ui_state.audio_muted }))
        }
        "playback.status" => Ok(json!({
            "playing": session.playing,
            "time": session.current_time,
            "loop": session.ui_state.playback_loop,
            "speed": session.ui_state.playback_speed,
            "levelsDb": session.last_audio_levels_db,
            "peaksDb": session.last_audio_peaks_db,
        })),
        "playback.setSpeed" => {
            session.ui_state.playback_speed = get_f64(p, "speed").unwrap_or(1.0).clamp(0.1, 8.0);
            Ok(json!({ "speed": session.ui_state.playback_speed }))
        }

        // ---- VIEW ----
        "view.zoomIn" => {
            let z = (session.ui_state.zoom.unwrap_or(1.0) * 1.25).min(16.0);
            session.ui_state.zoom = Some(z);
            Ok(json!({ "zoom": z }))
        }
        "view.zoomOut" => {
            let z = (session.ui_state.zoom.unwrap_or(1.0) * 0.8).max(0.05);
            session.ui_state.zoom = Some(z);
            Ok(json!({ "zoom": z }))
        }
        "view.zoomFit" => { session.ui_state.zoom = None; Ok(json!({ "zoom": Value::Null })) }
        "view.zoom100" => { session.ui_state.zoom = Some(1.0); Ok(json!({ "zoom": 1.0 })) }
        "view.zoom200" => { session.ui_state.zoom = Some(2.0); Ok(json!({ "zoom": 2.0 })) }
        "view.zoom50" => { session.ui_state.zoom = Some(0.5); Ok(json!({ "zoom": 0.5 })) }
        "view.setZoom" => {
            session.ui_state.zoom = get_f64(p, "zoom").map(|z| z.clamp(0.05, 16.0) as f32);
            Ok(json!({ "zoom": session.ui_state.zoom }))
        }
        "view.setPan" => (|| {
            let arr = p.get("pan").and_then(|v| v.as_array()).ok_or("Requires 'pan' [x,y]")?;
            if arr.len() < 2 { return Err("pan must have 2 numbers".to_string()); }
            session.ui_state.pan = [arr[0].as_f64().unwrap_or(0.0) as f32, arr[1].as_f64().unwrap_or(0.0) as f32];
            Ok(json!({ "pan": session.ui_state.pan }))
        })(),
        "view.resetPan" => { session.ui_state.pan = [0.0, 0.0]; Ok(json!({ "pan": [0.0, 0.0] })) }
        "view.toggleGrid" => { session.ui_state.grid = !session.ui_state.grid; Ok(json!({ "grid": session.ui_state.grid })) }
        "view.toggleRulers" => { session.ui_state.rulers = !session.ui_state.rulers; Ok(json!({ "rulers": session.ui_state.rulers })) }
        "view.toggleGuides" => { session.ui_state.guides_visible = !session.ui_state.guides_visible; Ok(json!({ "guides": session.ui_state.guides_visible })) }
        "view.lockGuides" => { session.ui_state.guides_locked = !session.ui_state.guides_locked; Ok(json!({ "guidesLocked": session.ui_state.guides_locked })) }
        "view.clearGuides" => { session.ui_state.guides.clear(); Ok(json!({ "count": 0 })) }
        "view.addGuide" | "view.addPercentGuide" => {
            let g = ViewerGuide {
                orientation: get_str(p, "orientation").unwrap_or("vertical").to_string(),
                position: get_f64(p, "position").unwrap_or(50.0),
                percent: id == "view.addPercentGuide" || get_bool(p, "percent").unwrap_or(false),
            };
            session.ui_state.guides.push(g.clone());
            Ok(json!({ "guide": g, "count": session.ui_state.guides.len() }))
        }
        "view.moveGuide" => (|| {
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            let pos = get_f64(p, "position").ok_or("Requires 'position'")?;
            let g = session.ui_state.guides.get_mut(idx).ok_or("Guide not found")?;
            g.position = pos;
            Ok(json!({ "index": idx, "position": pos }))
        })(),
        "view.removeGuide" => (|| {
            let idx = get_usize(p, "index").ok_or("Requires 'index'")?;
            if idx >= session.ui_state.guides.len() { return Err("Guide not found".to_string()); }
            session.ui_state.guides.remove(idx);
            Ok(json!({ "removed": idx }))
        })(),
        "view.convertGuides" => {
            let to_pct = get_str(p, "to") == Some("percent");
            let (cw, ch) = session.active_comp().map(|c| (c.width as f64, c.height as f64)).unwrap_or((1920.0, 1080.0));
            for g in &mut session.ui_state.guides {
                let dim = if g.orientation == "horizontal" { ch } else { cw };
                if to_pct && !g.percent {
                    g.position = (g.position / dim) * 100.0;
                    g.percent = true;
                } else if !to_pct && g.percent {
                    g.position = (g.position / 100.0) * dim;
                    g.percent = false;
                }
            }
            Ok(json!({ "guides": session.ui_state.guides }))
        }
        "view.toggleSafeMargins" => { session.ui_state.safe_margins = !session.ui_state.safe_margins; Ok(json!({ "safeMargins": session.ui_state.safe_margins })) }
        "view.toggleTransparencyGrid" => { session.ui_state.transparency_grid = !session.ui_state.transparency_grid; Ok(json!({ "transparencyGrid": session.ui_state.transparency_grid })) }
        "view.snapping" => {
            session.ui_state.snapping = get_bool(p, "enabled").unwrap_or(!session.ui_state.snapping);
            Ok(json!({ "snapping": session.ui_state.snapping }))
        }
        "view.snappingOptions" => {
            if let Some(v) = get_bool(p, "edgesExtended") { session.ui_state.snapping_edges_extended = v; }
            if let Some(v) = get_bool(p, "collapsedFeatures") { session.ui_state.snapping_collapsed_features = v; }
            Ok(json!({ "edgesExtended": session.ui_state.snapping_edges_extended, "collapsedFeatures": session.ui_state.snapping_collapsed_features }))
        }
        "view.channel" => {
            session.ui_state.channel = get_str(p, "channel").unwrap_or("rgb").to_string();
            session.ui_state.channel_colorized = get_bool(p, "colorized").unwrap_or(false);
            Ok(json!({ "channel": session.ui_state.channel, "colorized": session.ui_state.channel_colorized }))
        }
        "view.channel.rgb" => { session.ui_state.channel = "rgb".into(); session.ui_state.channel_colorized = false; Ok(json!({"channel":"rgb"})) }
        "view.channel.red" => { session.ui_state.channel = "red".into(); session.ui_state.channel_colorized = false; Ok(json!({"channel":"red"})) }
        "view.channel.green" => { session.ui_state.channel = "green".into(); session.ui_state.channel_colorized = false; Ok(json!({"channel":"green"})) }
        "view.channel.blue" => { session.ui_state.channel = "blue".into(); session.ui_state.channel_colorized = false; Ok(json!({"channel":"blue"})) }
        "view.channel.alpha" => { session.ui_state.channel = "alpha".into(); session.ui_state.channel_colorized = false; Ok(json!({"channel":"alpha"})) }
        "view.channel.redColorized" => { session.ui_state.channel = "red".into(); session.ui_state.channel_colorized = true; Ok(json!({"channel":"red","colorized":true})) }
        "view.channel.greenColorized" => { session.ui_state.channel = "green".into(); session.ui_state.channel_colorized = true; Ok(json!({"channel":"green","colorized":true})) }
        "view.channel.blueColorized" => { session.ui_state.channel = "blue".into(); session.ui_state.channel_colorized = true; Ok(json!({"channel":"blue","colorized":true})) }
        "view.channel.rgbStraight" => { session.ui_state.channel = "rgbStraight".into(); Ok(json!({"channel":"rgbStraight"})) }
        "view.exposure" => {
            if let Some(stops) = get_f64(p, "stops") {
                session.ui_state.exposure_stops = stops.clamp(-20.0, 20.0) as f32;
            } else if let Some(delta) = get_f64(p, "delta") {
                session.ui_state.exposure_stops = (session.ui_state.exposure_stops + delta as f32).clamp(-20.0, 20.0);
            }
            Ok(json!({ "exposure": session.ui_state.exposure_stops }))
        }
        "view.resetExposure" => { session.ui_state.exposure_stops = 0.0; Ok(json!({ "exposure": 0.0 })) }
        "view.takeSnapshot" => (|| {
            let f = session.render_current_frame()?;
            session.snapshot_frame = Some(f.color);
            Ok(json!({ "snapshotCaptured": true }))
        })(),
        "view.showSnapshot" => {
            session.ui_state.show_snapshot = !session.ui_state.show_snapshot;
            Ok(json!({ "showSnapshot": session.ui_state.show_snapshot }))
        }
        "view.fastPreviewMode" => {
            let m = get_str(p, "mode").unwrap_or("off");
            session.ui_state.fast_preview_mode = m.to_string();
            session.show_wireframes = m == "wireframe";
            Ok(json!({ "mode": m }))
        }
        "view.fastPreviews.off" => { session.ui_state.fast_preview_mode = "off".into(); session.show_wireframes = false; Ok(json!({"mode":"off"})) }
        "view.fastPreviews.adaptive" => { session.ui_state.fast_preview_mode = "adaptive".into(); Ok(json!({"mode":"adaptive"})) }
        "view.fastPreviews.draft" => { session.ui_state.fast_preview_mode = "draft".into(); Ok(json!({"mode":"draft"})) }
        "view.fastPreviews.fastDraft" => { session.ui_state.fast_preview_mode = "fastDraft".into(); Ok(json!({"mode":"fastDraft"})) }
        "view.fastPreviews.wireframe" => { session.ui_state.fast_preview_mode = "wireframe".into(); session.show_wireframes = true; Ok(json!({"mode":"wireframe"})) }
        "view.res.full" => { session.resolution_scale = 1.0; Ok(json!({ "resolutionScale": 1.0 })) }
        "view.res.half" => { session.resolution_scale = 0.5; Ok(json!({ "resolutionScale": 0.5 })) }
        "view.res.third" => { session.resolution_scale = 1.0 / 3.0; Ok(json!({ "resolutionScale": session.resolution_scale })) }
        "view.res.quarter" => { session.resolution_scale = 0.25; Ok(json!({ "resolutionScale": 0.25 })) }
        "view.res.auto" => { session.resolution_scale = 1.0; Ok(json!({ "resolutionScale": 1.0, "auto": true })) }
        "view.res.custom" => {
            let factor = get_f64(p, "factor").unwrap_or(1.0).clamp(1.0, 16.0);
            session.resolution_scale = (1.0 / factor) as f32;
            Ok(json!({ "resolutionScale": session.resolution_scale }))
        }
        "view.setRegionOfInterest" => (|| {
            let arr = p.get("rect").and_then(|v| v.as_array()).ok_or("Requires 'rect' [x,y,w,h]")?;
            if arr.len() != 4 { return Err("rect must contain 4 numbers".to_string()); }
            let r = [
                arr[0].as_f64().unwrap_or(0.0) as f32,
                arr[1].as_f64().unwrap_or(0.0) as f32,
                arr[2].as_f64().unwrap_or(100.0) as f32,
                arr[3].as_f64().unwrap_or(100.0) as f32,
            ];
            session.ui_state.region_of_interest = Some(r);
            Ok(json!({ "rect": r }))
        })(),
        "view.clearRegionOfInterest" => { session.ui_state.region_of_interest = None; Ok(json!({ "rect": Value::Null })) }
        "view.layout" => {
            let views = get_u64(p, "views").unwrap_or(1);
            let clamped = match views { 2 => 2, 4 => 4, _ => 1 };
            session.ui_state.view_layout = clamped;
            Ok(json!({ "views": clamped }))
        }
        "view.activatePane" => {
            let pos = get_u64(p, "position").unwrap_or(0).min(3) as u8;
            session.ui_state.active_pane = pos;
            Ok(json!({ "activePosition": pos }))
        }
        "view.setPaneView" => (|| {
            let pos = get_u64(p, "position").or_else(|| get_u64(p, "pane")).unwrap_or(session.ui_state.active_pane as u64).min(3) as usize;
            let view = get_str(p, "view").ok_or("Requires 'view'")?;
            session.ui_state.pane_views[pos] = view.to_string();
            if pos == session.ui_state.active_pane as usize
                && let Some(cv) = parse_camera_view(view)
            {
                session.active_camera_view = cv;
            }
            Ok(json!({ "position": pos, "view": view }))
        })(),
        "view.get3D" => Ok(json!({
            "views": session.ui_state.view_layout,
            "activePosition": session.ui_state.active_pane,
            "paneViews": session.ui_state.pane_views,
            "activeCameraView": session.active_camera_view,
        })),
        "view.cameraView" => (|| {
            let v = get_str(p, "view").ok_or("Requires 'view'")?;
            let cv = parse_camera_view(v).ok_or_else(|| format!("Unknown camera view '{v}'"))?;
            session.active_camera_view = cv;
            Ok(json!({ "cameraView": cv }))
        })(),
        "view.toggleWireframes" => {
            session.show_wireframes = !session.show_wireframes;
            Ok(json!({ "showWireframes": session.show_wireframes }))
        }

        // ---- WINDOW & DOCKING ----
        "window.workspace" => (|| {
            let name = get_str(p, "name").ok_or("Requires 'name'")?;
            session.ui_state.workspace = name.to_string();
            Ok(json!({ "workspace": name }))
        })(),
        "window.resetWorkspace" => Ok(json!({ "workspace": session.ui_state.workspace, "reset": true })),
        "window.saveWorkspace" => Ok(json!({ "workspace": session.ui_state.workspace, "saved": true })),
        "window.saveWorkspaceAs" => (|| {
            let name = get_str(p, "name").ok_or("Requires 'name'")?.to_string();
            if !session.ui_state.saved_workspaces.contains(&name) {
                session.ui_state.saved_workspaces.push(name.clone());
            }
            session.ui_state.workspace = name.clone();
            Ok(json!({ "workspace": name, "workspaces": session.ui_state.saved_workspaces }))
        })(),
        "window.editWorkspaces" => {
            if let Some(del) = get_str(p, "delete") {
                session.ui_state.saved_workspaces.retain(|w| w != del);
            }
            Ok(json!({ "workspaces": session.ui_state.saved_workspaces }))
        }
        "window.dockAction" | "window.panel.layout" => (|| {
            let action = p.get("action").and_then(|v| v.as_object()).ok_or("Requires 'action' object")?;
            if action.contains_key("Open") || action.contains_key("OpenAt") {
                return Err("Raw Open / OpenAt actions are refused; use panel open commands instead".to_string());
            }
            Ok(json!({ "applied": true, "workspace": session.ui_state.workspace }))
        })(),
        "window.dockPanel" | "window.panel.dock" | "window.panel.move" => {
            let panel = get_str(p, "panel").unwrap_or("Timeline").to_string();
            session.ui_state.floating_panels.remove(&panel);
            if !session.ui_state.open_panels.contains(&panel) {
                session.ui_state.open_panels.push(panel.clone());
            }
            Ok(json!({ "panel": panel, "docked": true }))
        }
        "window.floatPanel" | "window.panel.float" => (|| {
            let panel = get_str(p, "panel").ok_or("Requires 'panel'")?.to_string();
            let rect = if let Some(arr) = p.get("rect").and_then(|v| v.as_array()) {
                if arr.len() != 4 || arr.iter().any(|x| x.as_f64().is_none_or(|n| !n.is_finite())) {
                    return Err("rect must contain exactly 4 finite numbers".to_string());
                }
                [
                    arr[0].as_f64().unwrap() as f32,
                    arr[1].as_f64().unwrap() as f32,
                    arr[2].as_f64().unwrap() as f32,
                    arr[3].as_f64().unwrap() as f32,
                ]
            } else {
                [
                    get_f64(p, "x").unwrap_or(200.0) as f32,
                    get_f64(p, "y").unwrap_or(140.0) as f32,
                    get_f64(p, "width").unwrap_or(420.0) as f32,
                    get_f64(p, "height").unwrap_or(320.0) as f32,
                ]
            };
            session.ui_state.floating_panels.insert(panel.clone(), rect);
            Ok(json!({ "panel": panel, "rect": rect }))
        })(),
        "window.closePanel" | "window.panel.close" => {
            let panel = get_str(p, "panel").unwrap_or("");
            session.ui_state.open_panels.retain(|x| x != panel);
            session.ui_state.floating_panels.remove(panel);
            Ok(json!({ "panel": panel, "closed": true }))
        }
        "window.panel.activate" => {
            let panel = get_str(p, "panel").unwrap_or("Timeline").to_string();
            if !session.ui_state.open_panels.contains(&panel) {
                session.ui_state.open_panels.push(panel.clone());
            }
            Ok(json!({ "panel": panel, "active": true }))
        }
        "window.panel.closeGroup" | "window.panel.closeOthers" | "window.panel.minimize" | "window.panel.iconic" => {
            Ok(json!({ "ok": true, "command": id }))
        }
        "window.panelWindow" | "window.panel.window" => {
            let panel = get_str(p, "panel").unwrap_or("Info").to_string();
            let currently_floating = session.ui_state.floating_panels.contains_key(&panel);
            let want = get_bool(p, "window").or_else(|| get_bool(p, "native")).unwrap_or(!currently_floating);
            if want {
                session.ui_state.floating_panels.insert(panel.clone(), [160.0, 120.0, 420.0, 320.0]);
            } else {
                session.ui_state.floating_panels.remove(&panel);
            }
            Ok(json!({ "window": want }))
        }
        "window.theme" => (|| {
            let theme = get_str(p, "theme").ok_or("Requires 'theme'")?;
            session.ui_state.theme = theme.to_string();
            Ok(json!({ "theme": theme }))
        })(),

        // ---- TIMELINE & FLOWCHART ----
        "timeline.column" => (|| {
            let col = get_str(p, "column").ok_or("Requires 'column'")?.to_string();
            let hidden = session.ui_state.timeline_hidden_columns.contains(&col);
            let visible = get_bool(p, "visible").unwrap_or(hidden);
            if visible {
                session.ui_state.timeline_hidden_columns.retain(|c| c != &col);
            } else if !hidden {
                session.ui_state.timeline_hidden_columns.push(col.clone());
            }
            Ok(json!({ "column": col, "visible": visible }))
        })(),
        "timeline.columnWidth" => (|| {
            let col = get_str(p, "column").ok_or("Requires 'column'")?.to_string();
            let width = if let Some(w) = get_f64(p, "width") {
                let wf = w.clamp(24.0, 800.0) as f32;
                session.ui_state.timeline_column_widths.insert(col.clone(), wf);
                wf
            } else {
                session.ui_state.timeline_column_widths.remove(&col);
                120.0
            };
            Ok(json!({ "column": col, "width": width }))
        })(),
        "timeline.moveColumn" => (|| {
            let col = get_str(p, "column").ok_or("Requires 'column'")?.to_string();
            let before = get_str(p, "before");
            session.ui_state.timeline_columns.retain(|c| c != &col);
            if let Some(b) = before
                && let Some(idx) = session.ui_state.timeline_columns.iter().position(|c| c == b)
            {
                session.ui_state.timeline_columns.insert(idx, col);
            } else {
                session.ui_state.timeline_columns.push(col);
            }
            Ok(json!({ "order": session.ui_state.timeline_columns }))
        })(),
        "timeline.sourceName" => {
            session.ui_state.timeline_source_name = get_bool(p, "value").unwrap_or(!session.ui_state.timeline_source_name);
            Ok(json!({ "sourceName": session.ui_state.timeline_source_name }))
        }
        "timeline.search" => {
            session.ui_state.timeline_search = get_str(p, "query").unwrap_or("").to_string();
            Ok(json!({ "query": session.ui_state.timeline_search }))
        }
        "timeline.twirlSelected" | "timeline.collapseAll" | "timeline.zoomIn" | "timeline.zoomOut" | "timeline.zoomFit" => {
            Ok(json!({ "ok": true, "command": id }))
        }
        "timeline.toggleGraphEditor" => {
            session.ui_state.graph_editor = !session.ui_state.graph_editor;
            Ok(json!({ "graphEditor": session.ui_state.graph_editor }))
        }
        "timeline.graphMode" => {
            let mode = get_str(p, "mode").unwrap_or("speed");
            session.ui_state.graph_mode = mode.to_string();
            Ok(json!({ "mode": mode }))
        }
        "flowchart.options" => {
            if let Some(v) = get_bool(p, "layers") { session.ui_state.flowchart_layers = v; }
            if let Some(v) = get_bool(p, "effects") { session.ui_state.flowchart_effects = v; }
            if let Some(v) = get_bool(p, "solids") { session.ui_state.flowchart_solids = v; }
            if let Some(d) = get_str(p, "direction") { session.ui_state.flowchart_direction = d.to_string(); }
            Ok(json!({
                "layers": session.ui_state.flowchart_layers,
                "effects": session.ui_state.flowchart_effects,
                "solids": session.ui_state.flowchart_solids,
                "direction": session.ui_state.flowchart_direction,
            }))
        }
        "flowchart.graph" => build_flowchart_graph(session, p),

        _ => return None,
    };
    Some(res)
}

fn step_frames(session: &mut StudioSession, delta: f64) -> Result<Value, String> {
    let (fps, dur) = session
        .active_comp()
        .map(|c| (c.frame_rate.as_f64(), c.duration))
        .unwrap_or((30.0, 10.0));
    session.current_time = (session.current_time + delta / fps).clamp(0.0, dur);
    Ok(json!({ "time": session.current_time }))
}

fn parse_camera_view(s: &str) -> Option<CameraView> {
    let k: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    match k.as_str() {
        "activecamera" | "active" => Some(CameraView::ActiveCamera),
        "front" => Some(CameraView::Front),
        "left" => Some(CameraView::Left),
        "top" => Some(CameraView::Top),
        "back" => Some(CameraView::Back),
        "right" => Some(CameraView::Right),
        "bottom" => Some(CameraView::Bottom),
        "custom1" | "customview1" => Some(CameraView::Custom1),
        "custom2" | "customview2" => Some(CameraView::Custom2),
        "custom3" | "customview3" => Some(CameraView::Custom3),
        _ => None,
    }
}

fn build_flowchart_graph(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let cid = session.resolve_comp_id(p.get("comp"))?;
    let comp = session.project.comp_by_id(cid).ok_or("Comp not found")?;
    let mut nodes = vec![json!({
        "id": format!("comp:{}", comp.id),
        "kind": "comp",
        "label": comp.name,
    })];
    let mut edges = Vec::new();
    if session.ui_state.flowchart_layers {
        for layer in &comp.layers {
            if !session.ui_state.flowchart_solids && layer.kind == crate::model::LayerKind::Solid {
                continue;
            }
            let lid = format!("layer:{}", layer.uid);
            nodes.push(json!({
                "id": lid,
                "kind": layer.kind.name().to_lowercase(),
                "label": layer.name,
            }));
            edges.push(json!({ "from": lid, "to": format!("comp:{}", comp.id), "kind": "composite" }));
            if let Some(pid) = layer.parent_id {
                edges.push(json!({ "from": format!("layer:{pid}"), "to": format!("layer:{}", layer.uid), "kind": "parent" }));
            }
            if let Some(sid) = layer.source_id
                && let Some(item) = session.project.item_by_id(sid)
            {
                let snid = format!("item:{sid}");
                nodes.push(json!({ "id": snid, "kind": item.kind_name().to_lowercase(), "label": item.name() }));
                edges.push(json!({ "from": snid, "to": format!("layer:{}", layer.uid), "kind": "source" }));
            }
            if session.ui_state.flowchart_effects {
                for eff in &layer.effects {
                    let eid = format!("effect:{}", eff.uid);
                    nodes.push(json!({ "id": eid, "kind": "effect", "label": eff.name }));
                    edges.push(json!({ "from": eid, "to": format!("layer:{}", layer.uid), "kind": "effect" }));
                }
            }
        }
    }
    Ok(json!({
        "compId": comp.id,
        "direction": session.ui_state.flowchart_direction,
        "nodes": nodes,
        "edges": edges,
    }))
}
