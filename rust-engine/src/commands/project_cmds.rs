//! Project, File, Edit, Footage, App, Command, Editor, Jobs, Prefs, and Shortcuts commands.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::aep::{export_aep, import_aep, import_aepx};
use crate::export::{decode_image_with_ext, import_psd_as_comp, import_svg_as_shape_layer, read_aiff, read_wav};
use crate::lottie::{export_comp_to_dotlottie, export_comp_to_lottie, import_dotlottie, import_lottie_json};
use crate::model::{ColorSpace, FolderItem, FootageItem, FootageKind, FrameRate, Project, ProjectItem};
use crate::script::run_script;
use crate::session::StudioSession;
use crate::showcase::{ShowcaseKind, build_showcase};

use super::{CommandSpec, cmd, command_catalog_slice, empty_schema, find_command, get_bool, get_f64, get_str, get_u64, get_usize};

pub fn catalog() -> Vec<CommandSpec> {
    vec![
        // File (34)
        cmd("file.new", "New Project", "File", "Ctrl+Alt+N", "Create a fresh project with a default Main composition.", json!({"type":"object","properties":{"name":{"type":"string"}}})),
        cmd("file.open", "Open Project", "File", "Ctrl+O", "Open an .ecproj project file.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.save", "Save Project", "File", "Ctrl+S", "Save the current project to its file path.", json!({"type":"object","properties":{"path":{"type":"string"}}})),
        cmd("file.saveAs", "Save Project As", "File", "Ctrl+Shift+S", "Save the project to a specified .ecproj path.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.incrementAndSave", "Increment and Save", "File", "Ctrl+Alt+Shift+S", "Save an incremented copy of the project.", empty_schema()),
        cmd("file.revert", "Revert Project", "File", "", "Reload the project from disk, discarding unsaved edits.", empty_schema()),
        cmd("file.close", "Close Project", "File", "Ctrl+W", "Close the current project and reset to an empty session.", empty_schema()),
        cmd("file.closeAll", "Close All", "File", "Ctrl+Alt+W", "Close all open compositions and reset project.", empty_schema()),
        cmd("file.import", "Import File", "File", "Ctrl+I", "Import image, audio, video, SVG, PSD, Lottie, JSON, or 3D model into Project panel.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"},"name":{"type":"string"},"asSequence":{"type":"boolean"}}})),
        cmd("file.importMultiple", "Import Multiple Files", "File", "Ctrl+Alt+I", "Import multiple media paths into the project.", json!({"type":"object","required":["paths"],"properties":{"paths":{"type":"array","items":{"type":"string"}}}})),
        cmd("file.importFolder", "Import Folder", "File", "", "Import all supported files inside a directory.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.importSequence", "Import Image Sequence", "File", "", "Import a numbered image sequence as footage.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"},"fps":{"type":"number"}}})),
        cmd("file.importLottie", "Import Lottie", "File", "", "Import a Lottie JSON (.json) or dotLottie (.lottie) animation as an editable comp.", json!({"type":"object","properties":{"path":{"type":"string"},"json":{"type":"string"}}})),
        cmd("file.exportLottie", "Export Lottie JSON", "File", "", "Export a composition to Bodymovin/Lottie JSON.", json!({"type":"object","properties":{"comp":{},"path":{"type":"string"}}})),
        cmd("file.exportDotLottie", "Export dotLottie", "File", "", "Export a composition to a compressed .lottie archive.", json!({"type":"object","required":["path"],"properties":{"comp":{},"path":{"type":"string"}}})),
        cmd("file.importAep", "Import After Effects (.aep)", "File", "", "Import a binary .aep (RIFX) project.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.importAepx", "Import After Effects XML (.aepx)", "File", "", "Import an XML .aepx project.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.exportAep", "Export After Effects (.aep)", "File", "", "Export the current project to binary .aep (RIFX).", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.importSvg", "Import SVG as Shape Layer", "File", "", "Import an SVG file or markup string as an editable shape layer.", json!({"type":"object","properties":{"path":{"type":"string"},"svg":{"type":"string"},"name":{"type":"string"},"comp":{}}})),
        cmd("file.importPsd", "Import Layered PSD", "File", "", "Import a layered Photoshop .psd file as a composition.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"},"name":{"type":"string"}}})),
        cmd("file.reloadFootage", "Reload Footage", "File", "Ctrl+Alt+L", "Reload cached pixels/audio for a footage item.", json!({"type":"object","properties":{"item":{"type":"integer"}}})),
        cmd("file.replaceFootage", "Replace Footage", "File", "Ctrl+H", "Replace a footage item's file path.", json!({"type":"object","required":["item","path"],"properties":{"item":{"type":"integer"},"path":{"type":"string"}}})),
        cmd("file.createProxy", "Create Proxy", "File", "", "Queue or assign a proxy render for a footage or comp item.", json!({"type":"object","properties":{"item":{"type":"integer"},"path":{"type":"string"}}})),
        cmd("file.setProxy", "Set Proxy", "File", "", "Attach a proxy file to a footage item.", json!({"type":"object","required":["item","path"],"properties":{"item":{"type":"integer"},"path":{"type":"string"},"enable":{"type":"boolean"}}})),
        cmd("file.removeProxy", "Remove Proxy", "File", "", "Detach proxy from a footage item.", json!({"type":"object","required":["item"],"properties":{"item":{"type":"integer"}}})),
        cmd("file.collectFiles", "Collect Files", "File", "", "Report all referenced media files for collection.", empty_schema()),
        cmd("file.consolidateFootage", "Consolidate All Footage", "File", "", "Deduplicate footage items sharing identical paths.", empty_schema()),
        cmd("file.reduceProject", "Reduce Project", "File", "", "Remove items not used by the active composition.", empty_schema()),
        cmd("file.removeUnusedFootage", "Remove Unused Footage", "File", "", "Remove footage items not referenced by any layer.", empty_schema()),
        cmd("file.projectSettings", "Project Settings", "File", "Ctrl+Alt+Shift+K", "Update project bit depth and working color space.", json!({"type":"object","properties":{"bitsPerChannel":{"type":"integer"},"colorSpace":{"type":"string"}}})),
        cmd("file.runScript", "Run ExtendScript", "File", "", "Execute inline ExtendScript (.jsx) code.", json!({"type":"object","required":["code"],"properties":{"code":{"type":"string"}}})),
        cmd("file.runScriptFile", "Run Script File", "File", "", "Execute an ExtendScript (.jsx) file from disk.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("file.info", "File Info", "File", "", "Inspect current project file path and dirty state.", empty_schema()),
        cmd("file.openRecent", "Open Recent", "File", "", "List or open recent project paths.", empty_schema()),

        // Edit (26)
        cmd("edit.undo", "Undo", "Edit", "Ctrl+Z", "Undo the last mutating command.", empty_schema()),
        cmd("edit.redo", "Redo", "Edit", "Ctrl+Shift+Z", "Redo the last undone command.", empty_schema()),
        cmd("edit.cut", "Cut", "Edit", "Ctrl+X", "Cut selected layers to internal clipboard.", empty_schema()),
        cmd("edit.copy", "Copy", "Edit", "Ctrl+C", "Copy selected layers to internal clipboard.", empty_schema()),
        cmd("edit.copyWithPropertyLinks", "Copy with Property Links", "Edit", "Ctrl+Alt+C", "Copy selected layers with expression links to original.", empty_schema()),
        cmd("edit.copyExpressionOnly", "Copy Expression Only", "Edit", "", "Copy a property's expression to clipboard.", json!({"type":"object","properties":{"layer":{},"path":{"type":"string"}}})),
        cmd("edit.paste", "Paste", "Edit", "Ctrl+V", "Paste layers from internal clipboard into active comp.", empty_schema()),
        cmd("edit.pasteSvg", "Paste SVG Artwork", "Edit", "", "Paste SVG markup directly as a new editable shape layer.", json!({"type":"object","required":["svg"],"properties":{"svg":{"type":"string"},"name":{"type":"string"},"comp":{}}})),
        cmd("edit.clear", "Clear", "Edit", "Delete", "Delete selected layers.", empty_schema()),
        cmd("edit.delete", "Delete", "Edit", "Backspace", "Delete selected layers or specified target.", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("edit.duplicate", "Duplicate", "Edit", "Ctrl+D", "Duplicate selected layers (or a specified layer).", json!({"type":"object","properties":{"layer":{},"comp":{}}})),
        cmd("edit.splitLayer", "Split Layer", "Edit", "Ctrl+Shift+D", "Split selected layer(s) at the current time indicator.", json!({"type":"object","properties":{"layer":{},"time":{"type":"number"}}})),
        cmd("edit.liftWorkArea", "Lift Work Area", "Edit", "", "Remove layer segments inside the work area leaving a gap.", empty_schema()),
        cmd("edit.extractWorkArea", "Extract Work Area", "Edit", "", "Remove layer segments inside the work area and ripple remaining segments.", empty_schema()),
        cmd("edit.selectAll", "Select All", "Edit", "Ctrl+A", "Select all layers in the active composition.", empty_schema()),
        cmd("edit.deselectAll", "Deselect All", "Edit", "F2", "Clear layer and property selection.", empty_schema()),
        cmd("edit.invertSelection", "Invert Selection", "Edit", "", "Invert layer selection in the active composition.", empty_schema()),
        cmd("edit.selectLabelGroup", "Select Label Group", "Edit", "", "Select all layers sharing the same label color.", json!({"type":"object","properties":{"label":{"type":"integer"}}})),
        cmd("edit.purgeAllMemory", "Purge All Memory & Disk Cache", "Edit", "Ctrl+Alt+/", "Purge cached media and undo buffers.", empty_schema()),
        cmd("edit.purgeImageCache", "Purge Image Cache Memory", "Edit", "", "Clear cached footage images.", empty_schema()),
        cmd("edit.purgeDiskCache", "Purge Disk Cache", "Edit", "", "Report disk cache purge.", empty_schema()),
        cmd("edit.purgeUndo", "Purge Undo History", "Edit", "", "Clear undo and redo stacks.", empty_schema()),
        cmd("edit.templates.renderSettings", "Render Settings Templates", "Edit", "", "List available render settings templates.", empty_schema()),
        cmd("edit.templates.outputModule", "Output Module Templates", "Edit", "", "List available output module templates.", empty_schema()),
        cmd("edit.editOriginal", "Edit Original", "Edit", "Ctrl+E", "Return source path for external editing.", json!({"type":"object","properties":{"item":{"type":"integer"}}})),
        cmd("edit.history", "History State", "Edit", "", "Return undo/redo stack depths and top labels.", empty_schema()),

        // Project (22)
        cmd("project.summary", "Project Summary", "Project", "", "Return full structured overview of project, comps, and active comp.", empty_schema()),
        cmd("project.newFolder", "New Folder", "Project", "Ctrl+Alt+Shift+N", "Create a new folder in the Project panel.", json!({"type":"object","properties":{"name":{"type":"string"}}})),
        cmd("project.deleteItem", "Delete Project Item", "Project", "", "Delete a project item by id.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("project.renameItem", "Rename Project Item", "Project", "", "Rename a project item.", json!({"type":"object","required":["id","name"],"properties":{"id":{"type":"integer"},"name":{"type":"string"}}})),
        cmd("project.duplicateItem", "Duplicate Project Item", "Project", "", "Duplicate a project item.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("project.setLabel", "Set Item Label", "Project", "", "Set label color index on a project item.", json!({"type":"object","required":["id","label"],"properties":{"id":{"type":"integer"},"label":{"type":"integer"}}})),
        cmd("project.setComment", "Set Item Comment", "Project", "", "Set comment text on a project item.", json!({"type":"object","required":["id","comment"],"properties":{"id":{"type":"integer"},"comment":{"type":"string"}}})),
        cmd("project.setBitsPerChannel", "Set Color Depth", "Project", "", "Set project bit depth (8, 16, or 32).", json!({"type":"object","required":["bits"],"properties":{"bits":{"type":"integer","enum":[8,16,32]}}})),
        cmd("project.setColorSpace", "Set Working Color Space", "Project", "", "Set project working color space (sRGB, Linear, ACEScg, Rec.709).", json!({"type":"object","required":["colorSpace"],"properties":{"colorSpace":{"type":"string"}}})),
        cmd("project.moveToFolder", "Move Item to Folder", "Project", "", "Add a project item id into a folder item.", json!({"type":"object","required":["id","folder"],"properties":{"id":{"type":"integer"},"folder":{"type":"integer"}}})),
        cmd("project.interpretFootage", "Interpret Footage", "Project", "Ctrl+Alt+G", "Configure footage frame rate or sequence settings.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"},"fps":{"type":"number"},"isSequence":{"type":"boolean"}}})),
        cmd("project.findMissingFootage", "Find Missing Footage", "Project", "", "List footage items whose files are missing on disk.", empty_schema()),
        cmd("project.findUnusedFootage", "Find Unused Footage", "Project", "", "List footage items not referenced by any layer.", empty_schema()),
        cmd("project.columnWidth", "Set Project Column Width", "Project", "", "Get or set a Project panel column width.", json!({"type":"object","required":["column"],"properties":{"column":{"type":"string"},"width":{"type":"number"}}})),
        cmd("project.moveColumn", "Reorder Project Column", "Project", "", "Reorder a column in the Project panel.", json!({"type":"object","required":["column"],"properties":{"column":{"type":"string"},"before":{"type":"string"}}})),
        cmd("project.sort", "Sort Project Items", "Project", "", "Sort project items by name or kind.", json!({"type":"object","properties":{"by":{"type":"string"}}})),
        cmd("project.search", "Search Project Items", "Project", "", "Search items in the project bin by substring.", json!({"type":"object","properties":{"query":{"type":"string"}}})),
        cmd("project.listItems", "List Project Items", "Project", "", "List all items in the project bin.", empty_schema()),
        cmd("project.selectItem", "Select Project Item", "Project", "", "Select a project item (sets active comp if comp).", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("project.openItem", "Open Project Item", "Project", "", "Open a composition item as active comp.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("project.setName", "Rename Project", "Project", "", "Set the project display name.", json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}})),
        cmd("project.setActiveComp", "Set Active Composition", "Project", "", "Switch the active composition by id or name.", json!({"type":"object","required":["comp"],"properties":{"comp":{}}})),

        // Footage (8)
        cmd("footage.check", "Check Footage", "Footage", "", "Verify on-disk availability of all footage items.", empty_schema()),
        cmd("footage.reloadChanged", "Reload Changed Footage", "Footage", "", "Reload all footage items whose on-disk files exist.", empty_schema()),
        cmd("footage.relink", "Relink Footage", "Footage", "", "Relink a footage item to a new path.", json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"integer"},"path":{"type":"string"}}})),
        cmd("footage.info", "Footage Info", "Footage", "", "Inspect metadata for a footage item.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("footage.toggleProxy", "Toggle Proxy Use", "Footage", "", "Enable or disable proxy usage on a footage item.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"},"useProxy":{"type":"boolean"}}})),
        cmd("footage.setFrameRate", "Set Footage Frame Rate", "Footage", "", "Override interpreted frame rate on footage.", json!({"type":"object","required":["id","fps"],"properties":{"id":{"type":"integer"},"fps":{"type":"number"}}})),
        cmd("footage.setAlphaMode", "Set Footage Alpha Mode", "Footage", "", "Set alpha interpretation mode on footage.", json!({"type":"object","required":["id","mode"],"properties":{"id":{"type":"integer"},"mode":{"type":"string"}}})),
        cmd("footage.list", "List Footage", "Footage", "", "List all footage items in the project.", empty_schema()),

        // App / Command / Editor / Jobs / Prefs / Shortcuts (30)
        cmd("app.capabilities", "App Capabilities", "App", "", "Return engine version, counts, export formats, and feature flags.", empty_schema()),
        cmd("app.version", "App Version", "App", "", "Return RattleFX version info.", empty_schema()),
        cmd("app.about", "About RattleFX", "Help", "", "Return RattleFX credits and architecture summary.", empty_schema()),
        cmd("app.quit", "Quit RattleFX", "App", "Ctrl+Q", "Request application shutdown.", json!({"type":"object","properties":{"force":{"type":"boolean"}}})),
        cmd("app.checkForUpdates", "Check for Updates", "Help", "", "Report current build version.", empty_schema()),
        cmd("app.openShowcase", "Open Flagship Showcase", "File", "", "Load one of the 4 flagship showcase projects (title|particles|3d|lottie).", json!({"type":"object","required":["kind"],"properties":{"kind":{"type":"string"}}})),
        cmd("command.list", "List Commands", "Command", "", "List all registered engine commands with optional filter and JSON schemas.", json!({"type":"object","properties":{"filter":{"type":"string"},"enabledOnly":{"type":"boolean"},"schemas":{"type":"boolean"},"compact":{"type":"boolean"}}})),
        cmd("command.describe", "Describe Command", "Command", "", "Return detailed documentation and JSON Schema for one command.", json!({"type":"object","required":["command"],"properties":{"command":{"type":"string"}}})),
        cmd("command.search", "Search Commands", "Command", "", "Search commands by id, label, or description.", json!({"type":"object","required":["query"],"properties":{"query":{"type":"string"}}})),
        cmd("editor.state", "Editor State", "Editor", "", "Return active comp, current time, selection, playback, camera view, and UI state.", empty_schema()),
        cmd("editor.selectLayers", "Select Layers", "Editor", "", "Set selected layer UIDs.", json!({"type":"object","required":["layers"],"properties":{"layers":{"type":"array","items":{"type":"integer"}}}})),
        cmd("editor.selectProperties", "Select Properties", "Editor", "", "Set selected property UIDs.", json!({"type":"object","required":["properties"],"properties":{"properties":{"type":"array","items":{"type":"integer"}}}})),
        cmd("editor.clearSelection", "Clear Selection", "Editor", "", "Clear selected layers and properties.", empty_schema()),
        cmd("editor.consoleLog", "Read Console Log", "Editor", "", "Return session console log lines.", empty_schema()),
        cmd("editor.clearConsole", "Clear Console Log", "Editor", "", "Clear session console log.", empty_schema()),
        cmd("jobs.list", "List Background Jobs", "Jobs", "", "Return active and recent background jobs (Progress panel).", empty_schema()),
        cmd("jobs.cancel", "Cancel Background Job", "Jobs", "", "Cancel a running job by id.", json!({"type":"object","properties":{"id":{"type":"integer"}}})),
        cmd("jobs.clearCompleted", "Clear Completed Jobs", "Jobs", "", "Remove finished jobs from the Progress panel list.", empty_schema()),
        cmd("prefs.get", "Get Preference", "Preferences", "", "Read a preference key.", json!({"type":"object","required":["key"],"properties":{"key":{"type":"string"}}})),
        cmd("prefs.set", "Set Preference", "Preferences", "", "Set a preference key-value pair.", json!({"type":"object","required":["key","value"],"properties":{"key":{"type":"string"},"value":{}}})),
        cmd("prefs.reset", "Reset Preferences", "Preferences", "", "Restore default session preferences.", empty_schema()),
        cmd("prefs.list", "List Preferences", "Preferences", "", "Return all session preferences.", empty_schema()),
        cmd("prefs.autoSave", "Auto-Save Settings", "Preferences", "", "Configure auto-save enabled flag and interval.", json!({"type":"object","properties":{"enabled":{"type":"boolean"},"intervalMinutes":{"type":"integer"}}})),
        cmd("prefs.memory", "Memory & Performance Settings", "Preferences", "", "Configure RAM cache ceiling.", json!({"type":"object","properties":{"ramCacheMb":{"type":"integer"}}})),
        cmd("prefs.display", "Display Preferences", "Preferences", "", "Configure hardware acceleration and motion path display.", json!({"type":"object","properties":{"hardwareAccelerate":{"type":"boolean"}}})),
        cmd("shortcuts.list", "List Keyboard Shortcuts", "Preferences", "", "List effective keyboard shortcut bindings.", empty_schema()),
        cmd("shortcuts.set", "Set Keyboard Shortcut", "Preferences", "", "Bind a keyboard shortcut to a command ID.", json!({"type":"object","required":["command","shortcut"],"properties":{"command":{"type":"string"},"shortcut":{"type":"string"}}})),
        cmd("shortcuts.reset", "Reset Keyboard Shortcuts", "Preferences", "", "Restore default keyboard shortcuts.", empty_schema()),
        cmd("shortcuts.export", "Export Shortcuts JSON", "Preferences", "", "Return custom shortcut overrides as JSON.", empty_schema()),
        cmd("shortcuts.import", "Import Shortcuts JSON", "Preferences", "", "Load custom shortcut overrides from JSON object.", json!({"type":"object","required":["bindings"],"properties":{"bindings":{"type":"object"}}})),
    ]
}

pub fn dispatch(
    session: &mut StudioSession,
    id: &str,
    p: &Map<String, Value>,
) -> Option<Result<Value, String>> {
    let res = match id {
        // ---- FILE ----
        "file.new" => {
            let name = get_str(p, "name").unwrap_or("Untitled Project");
            let mut proj = Project::new(name);
            let comp_id = proj.create_comp("Main", 1920, 1080, FrameRate::FPS_30, 10.0);
            session.project = proj;
            session.history.clear();
            session.current_time = 0.0;
            session.selected_layers.clear();
            session.selected_properties.clear();
            session.dirty = false;
            Ok(json!({ "name": session.project.name, "activeCompId": comp_id }))
        }
        "file.open" => (|| {
            let path = get_str(p, "path").ok_or("file.open requires 'path'")?;
            let resolved = session.io.check_read(path)?;
            let text = session.io.read_to_string(path)?;
            let mut proj = Project::load_ecproj_str_with_io(&text, resolved.parent(), None, &session.io)?;
            proj.file_path = Some(resolved.clone());
            session.project = proj;
            session.history.clear();
            session.current_time = 0.0;
            session.selected_layers.clear();
            session.dirty = false;
            session.log(format!("Opened project {}", resolved.display()));
            Ok(json!({ "path": resolved.display().to_string(), "name": session.project.name, "compCount": session.project.comps().count() }))
        })(),
        "file.save" => (|| {
            let target: PathBuf = if let Some(path) = get_str(p, "path") {
                PathBuf::from(path)
            } else if let Some(ref existing) = session.project.file_path {
                existing.clone()
            } else {
                return Err("file.save: project has no file path; use file.saveAs with 'path'".to_string());
            };
            let json_str = session.project.save_ecproj_str()?;
            let written = session.io.write_string(&target, &json_str)?;
            session.project.file_path = Some(written.clone());
            session.dirty = false;
            Ok(json!({ "path": written.display().to_string(), "bytes": json_str.len() }))
        })(),
        "file.saveAs" => (|| {
            let path = get_str(p, "path").ok_or("file.saveAs requires 'path'")?;
            let json_str = session.project.save_ecproj_str()?;
            let written = session.io.write_string(path, &json_str)?;
            session.project.file_path = Some(written.clone());
            session.dirty = false;
            Ok(json!({ "path": written.display().to_string(), "bytes": json_str.len() }))
        })(),
        "file.incrementAndSave" => (|| {
            let current = session
                .project
                .file_path
                .clone()
                .ok_or("Cannot increment and save an unsaved project")?;
            let stem = current.file_stem().and_then(|s| s.to_str()).unwrap_or("project");
            let ext = current.extension().and_then(|s| s.to_str()).unwrap_or("ecproj");
            let parent = current.parent().unwrap_or_else(|| Path::new("."));
            let mut n = 1u32;
            let next = loop {
                let candidate = parent.join(format!("{stem}_{n}.{ext}"));
                if !candidate.exists() {
                    break candidate;
                }
                n += 1;
            };
            let json_str = session.project.save_ecproj_str()?;
            let written = session.io.write_string(&next, &json_str)?;
            session.project.file_path = Some(written.clone());
            session.dirty = false;
            Ok(json!({ "path": written.display().to_string() }))
        })(),
        "file.revert" => (|| {
            let path = session
                .project
                .file_path
                .clone()
                .ok_or("Cannot revert an unsaved project")?;
            let text = session.io.read_to_string(&path)?;
            let mut proj = Project::load_ecproj_str_with_io(&text, path.parent(), None, &session.io)?;
            proj.file_path = Some(path.clone());
            session.project = proj;
            session.history.clear();
            session.dirty = false;
            Ok(json!({ "reverted": path.display().to_string() }))
        })(),
        "file.close" | "file.closeAll" => {
            session.project = Project::new("Untitled Project");
            session.history.clear();
            session.selected_layers.clear();
            session.dirty = false;
            Ok(json!({ "closed": true }))
        }
        "file.import" => import_single_file(session, p),
        "file.importMultiple" => (|| {
            let paths = p
                .get("paths")
                .and_then(|v| v.as_array())
                .ok_or("file.importMultiple requires 'paths' array")?;
            let mut imported = Vec::new();
            for pv in paths {
                let path = pv.as_str().ok_or("Each entry in 'paths' must be a string")?;
                let mut sub = Map::new();
                sub.insert("path".to_string(), json!(path));
                imported.push(import_single_file(session, &sub)?);
            }
            Ok(json!({ "imported": imported, "count": imported.len() }))
        })(),
        "file.importFolder" => (|| {
            let path = get_str(p, "path").ok_or("file.importFolder requires 'path'")?;
            let entries = session.io.read_dir(path)?;
            let mut imported = Vec::new();
            for entry in entries {
                if entry.is_file() {
                    let mut sub = Map::new();
                    sub.insert("path".to_string(), json!(entry.display().to_string()));
                    if let Ok(res) = import_single_file(session, &sub) {
                        imported.push(res);
                    }
                }
            }
            Ok(json!({ "imported": imported, "count": imported.len() }))
        })(),
        "file.importSequence" => (|| {
            let path = get_str(p, "path").ok_or("file.importSequence requires 'path'")?;
            let resolved = session.io.check_read(path)?;
            let fps = get_f64(p, "fps").unwrap_or(30.0);
            let id = session.project.alloc_uid();
            let name = resolved.file_name().and_then(|s| s.to_str()).unwrap_or("Sequence").to_string();
            let mut item = FootageItem::new(id, name.clone(), resolved.clone(), FootageKind::Still);
            item.is_sequence = true;
            item.frame_rate = FrameRate::from_f64(fps);
            if let Ok(bytes) = session.io.read_bytes(&resolved)
                && let Some(ext) = resolved.extension().and_then(|e| e.to_str())
                && let Ok(img) = decode_image_with_ext(&bytes, ext)
            {
                item.width = img.width;
                item.height = img.height;
                item.cached_image = Some(img);
            }
            session.project.add_item(ProjectItem::Footage(item));
            Ok(json!({ "id": id, "name": name, "isSequence": true, "fps": fps }))
        })(),
        "file.importLottie" => (|| {
            let base_uid = session.project.next_uid;
            let report = if let Some(raw_json) = get_str(p, "json") {
                import_lottie_json(raw_json, base_uid)?
            } else if let Some(path) = get_str(p, "path") {
                let bytes = session.io.read_bytes(path)?;
                if path.to_ascii_lowercase().ends_with(".lottie") {
                    import_dotlottie(&bytes, base_uid)?
                } else {
                    let text = String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 Lottie JSON: {e}"))?;
                    import_lottie_json(&text, base_uid)?
                }
            } else {
                return Err("file.importLottie requires 'path' or 'json'".to_string());
            };
            let main_id = report.comp.id;
            let main_name = report.comp.name.clone();
            let precomp_count = report.precomps.len();
            for pc in report.precomps {
                session.project.add_comp(pc);
            }
            session.project.add_comp(report.comp);
            session.project.active_comp_id = Some(main_id);
            Ok(json!({ "compId": main_id, "name": main_name, "precompCount": precomp_count, "warnings": report.warnings }))
        })(),
        "file.exportLottie" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
            let report = export_comp_to_lottie(comp, Some(&session.project));
            if let Some(path) = get_str(p, "path") {
                let written = session.io.write_string(path, &report.json)?;
                Ok(json!({ "path": written.display().to_string(), "bytes": report.json.len(), "warnings": report.warnings }))
            } else {
                Ok(json!({ "json": report.json, "warnings": report.warnings }))
            }
        })(),
        "file.exportDotLottie" => (|| {
            let path = get_str(p, "path").ok_or("file.exportDotLottie requires 'path'")?;
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
            let (bytes, warnings) = export_comp_to_dotlottie(comp, Some(&session.project))?;
            let written = session.io.write_bytes(path, &bytes)?;
            Ok(json!({ "path": written.display().to_string(), "bytes": bytes.len(), "warnings": warnings }))
        })(),
        "file.importAep" => (|| {
            let path = get_str(p, "path").ok_or("file.importAep requires 'path'")?;
            let bytes = session.io.read_bytes(path)?;
            let report = import_aep(&bytes)?;
            session.project = report.project;
            Ok(json!({
                "name": session.project.name,
                "convertedItems": report.converted_items,
                "convertedLayers": report.converted_layers,
                "convertedEffects": report.converted_effects,
                "unmappedEffects": report.unmapped_effects,
                "warnings": report.warnings,
            }))
        })(),
        "file.importAepx" => (|| {
            let path = get_str(p, "path").ok_or("file.importAepx requires 'path'")?;
            let xml = session.io.read_to_string(path)?;
            let report = import_aepx(&xml)?;
            session.project = report.project;
            Ok(json!({
                "name": session.project.name,
                "convertedItems": report.converted_items,
                "convertedLayers": report.converted_layers,
                "convertedEffects": report.converted_effects,
                "unmappedEffects": report.unmapped_effects,
                "warnings": report.warnings,
            }))
        })(),
        "file.exportAep" => (|| {
            let path = get_str(p, "path").ok_or("file.exportAep requires 'path'")?;
            let report = export_aep(&session.project);
            let written = session.io.write_bytes(path, &report.bytes)?;
            Ok(json!({
                "path": written.display().to_string(),
                "bytes": report.bytes.len(),
                "convertedItems": report.converted_items,
                "convertedLayers": report.converted_layers,
                "convertedEffects": report.converted_effects,
                "unmappedEffects": report.unmapped_effects,
                "warnings": report.warnings,
            }))
        })(),
        "file.importSvg" | "edit.pasteSvg" => (|| {
            let svg = if let Some(markup) = get_str(p, "svg") {
                markup.to_string()
            } else if let Some(path) = get_str(p, "path") {
                session.io.read_to_string(path)?
            } else {
                return Err(format!("{id} requires 'svg' markup or 'path'"));
            };
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let duration = session.project.comp_by_id(comp_id).map(|c| c.duration).unwrap_or(10.0);
            let uid = session.project.alloc_uid();
            let name = get_str(p, "name").unwrap_or("SVG Shape");
            let layer = import_svg_as_shape_layer(&svg, uid, name, duration)?;
            let shape_count = layer.shapes.len();
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("Composition not found")?;
            comp.layers.insert(0, layer);
            session.selected_layers = vec![uid];
            Ok(json!({ "uid": uid, "name": name, "shapeCount": shape_count, "compId": comp_id }))
        })(),
        "file.importPsd" => (|| {
            let path = get_str(p, "path").ok_or("file.importPsd requires 'path'")?;
            let bytes = session.io.read_bytes(path)?;
            let comp_id = session.project.alloc_uid();
            let base_uid = session.project.next_uid;
            let name = get_str(p, "name")
                .or_else(|| Path::new(path).file_stem().and_then(|s| s.to_str()))
                .unwrap_or("PSD Comp");
            let psd = import_psd_as_comp(&bytes, comp_id, name, base_uid, 10.0)?;
            let layer_count = psd.comp.layers.len();
            let footage_count = psd.footage_items.len();
            for f in psd.footage_items {
                session.project.add_item(ProjectItem::Footage(f));
            }
            session.project.add_comp(psd.comp);
            session.project.active_comp_id = Some(comp_id);
            Ok(json!({ "compId": comp_id, "name": name, "layerCount": layer_count, "footageCount": footage_count, "warnings": psd.warnings }))
        })(),
        "file.reloadFootage" => (|| {
            let item_id = get_u64(p, "item").or_else(|| get_u64(p, "id"));
            let mut reloaded = 0usize;
            let ids: Vec<u64> = if let Some(id) = item_id {
                vec![id]
            } else {
                session.project.items.iter().filter_map(|it| match it { ProjectItem::Footage(f) => Some(f.id), _ => None }).collect()
            };
            for fid in ids {
                let path = session.project.footage_by_id(fid).map(|f| f.active_path().clone());
                if let Some(p_buf) = path
                    && let Ok(bytes) = session.io.read_bytes(&p_buf)
                    && let Some(ext) = p_buf.extension().and_then(|e| e.to_str())
                    && let Ok(img) = decode_image_with_ext(&bytes, ext)
                    && let Some(f) = session.project.footage_by_id_mut(fid)
                {
                    f.width = img.width;
                    f.height = img.height;
                    f.cached_image = Some(img);
                    reloaded += 1;
                }
            }
            Ok(json!({ "reloaded": reloaded }))
        })(),
        "file.replaceFootage" | "footage.relink" => (|| {
            let item_id = get_u64(p, "item").or_else(|| get_u64(p, "id")).ok_or("Requires 'item' or 'id'")?;
            let path = get_str(p, "path").ok_or("Requires 'path'")?;
            let resolved = session.io.check_read(path)?;
            let f = session.project.footage_by_id_mut(item_id).ok_or_else(|| format!("Footage {item_id} not found"))?;
            f.path = resolved.clone();
            Ok(json!({ "id": item_id, "path": resolved.display().to_string() }))
        })(),
        "file.createProxy" => (|| {
            let item_id = get_u64(p, "item").or_else(|| get_u64(p, "id"));
            if let Some(path) = get_str(p, "path") {
                let resolved = session.io.check_write(path)?;
                if let Some(fid) = item_id
                    && let Some(f) = session.project.footage_by_id_mut(fid)
                {
                    f.proxy_path = Some(resolved.clone());
                    f.use_proxy = true;
                }
                Ok(json!({ "proxyPath": resolved.display().to_string() }))
            } else if session.project.file_path.is_none() && session.io.is_confined() {
                Err("file.createProxy without an output path requires a saved project while confined".to_string())
            } else {
                Ok(json!({ "queued": true, "item": item_id }))
            }
        })(),
        "file.setProxy" => (|| {
            let item_id = get_u64(p, "item").or_else(|| get_u64(p, "id")).ok_or("file.setProxy requires 'item'")?;
            let path = get_str(p, "path").ok_or("file.setProxy requires 'path'")?;
            let resolved = session.io.check_read(path)?;
            let enable = get_bool(p, "enable").unwrap_or(true);
            let f = session.project.footage_by_id_mut(item_id).ok_or("Footage not found")?;
            f.proxy_path = Some(resolved.clone());
            f.use_proxy = enable;
            Ok(json!({ "id": item_id, "proxyPath": resolved.display().to_string(), "useProxy": enable }))
        })(),
        "file.removeProxy" => (|| {
            let item_id = get_u64(p, "item").or_else(|| get_u64(p, "id")).ok_or("file.removeProxy requires 'item'")?;
            let f = session.project.footage_by_id_mut(item_id).ok_or("Footage not found")?;
            f.proxy_path = None;
            f.use_proxy = false;
            Ok(json!({ "id": item_id, "proxyRemoved": true }))
        })(),
        "file.collectFiles" => {
            let files: Vec<String> = session
                .project
                .protected_source_paths()
                .into_iter()
                .map(|p| p.display().to_string())
                .collect();
            Ok(json!({ "files": files, "count": files.len() }))
        }
        "file.consolidateFootage" => {
            let mut seen = std::collections::HashMap::<PathBuf, u64>::new();
            let mut remaps = std::collections::HashMap::<u64, u64>::new();
            for item in &session.project.items {
                if let ProjectItem::Footage(f) = item {
                    if let Some(&orig) = seen.get(&f.path) {
                        remaps.insert(f.id, orig);
                    } else {
                        seen.insert(f.path.clone(), f.id);
                    }
                }
            }
            for item in &mut session.project.items {
                if let ProjectItem::Comp(c) = item {
                    for l in &mut c.layers {
                        if let Some(sid) = l.source_id
                            && let Some(&target) = remaps.get(&sid)
                        {
                            l.source_id = Some(target);
                        }
                    }
                }
            }
            let removed = remaps.len();
            session.project.items.retain(|it| !remaps.contains_key(&it.id()));
            Ok(json!({ "consolidated": removed }))
        }
        "file.reduceProject" => {
            let active_id = session.project.active_comp_id;
            let mut keep = std::collections::HashSet::new();
            if let Some(cid) = active_id {
                keep.insert(cid);
                if let Some(comp) = session.project.comp_by_id(cid) {
                    for l in &comp.layers {
                        if let Some(sid) = l.source_id {
                            keep.insert(sid);
                        }
                    }
                }
            }
            let before = session.project.items.len();
            session.project.items.retain(|it| keep.contains(&it.id()));
            Ok(json!({ "removed": before.saturating_sub(session.project.items.len()) }))
        }
        "file.removeUnusedFootage" => {
            let mut used = std::collections::HashSet::new();
            for comp in session.project.comps() {
                for l in &comp.layers {
                    if let Some(sid) = l.source_id {
                        used.insert(sid);
                    }
                }
            }
            let before = session.project.items.len();
            session.project.items.retain(|it| match it {
                ProjectItem::Footage(f) => used.contains(&f.id),
                _ => true,
            });
            Ok(json!({ "removed": before.saturating_sub(session.project.items.len()) }))
        }
        "file.projectSettings" => (|| {
            if let Some(bpc) = get_u64(p, "bitsPerChannel") {
                session.project.set_bits_per_channel(bpc as u8)?;
            }
            if let Some(cs) = get_str(p, "colorSpace") {
                session.project.color_space =
                    ColorSpace::from_name(cs).ok_or_else(|| format!("Unknown color space '{cs}'"))?;
            }
            Ok(json!({
                "bitsPerChannel": session.project.bits_per_channel,
                "colorSpace": session.project.color_space.name(),
            }))
        })(),
        "file.runScript" => (|| {
            if session.io.is_confined() {
                return Err("ExtendScript execution is disabled when I/O is confined".to_string());
            }
            let code = get_str(p, "code").ok_or("file.runScript requires 'code'")?;
            let res = run_script(code, &mut session.project, &session.io, None)?;
            session.script_windows.extend(res.windows.clone());
            Ok(json!({ "returnValue": res.return_value, "output": res.output, "windows": res.windows.len() }))
        })(),
        "file.runScriptFile" => (|| {
            if session.io.is_confined() {
                return Err("ExtendScript execution is disabled when I/O is confined".to_string());
            }
            let path = get_str(p, "path").ok_or("file.runScriptFile requires 'path'")?;
            let resolved = session.io.check_read(path)?;
            let code = session.io.read_to_string(&resolved)?;
            let res = run_script(&code, &mut session.project, &session.io, resolved.parent())?;
            session.script_windows.extend(res.windows.clone());
            Ok(json!({ "path": resolved.display().to_string(), "returnValue": res.return_value, "output": res.output }))
        })(),
        "file.info" => Ok(json!({
            "name": session.project.name,
            "path": session.project.file_path.as_ref().map(|x| x.display().to_string()),
            "dirty": session.dirty,
            "schemaVersion": session.project.schema_version,
        })),
        "file.openRecent" => Ok(json!({
            "recent": session.project.file_path.as_ref().map(|x| vec![x.display().to_string()]).unwrap_or_default()
        })),

        // ---- EDIT ----
        "edit.undo" => session.undo().map(|label| json!({ "undone": label })),
        "edit.redo" => session.redo().map(|label| json!({ "redone": label })),
        "edit.copy" | "edit.copyWithPropertyLinks" => (|| {
            let comp = session.active_comp().ok_or("No active composition")?;
            let copied: Vec<_> = comp
                .layers
                .iter()
                .filter(|l| session.selected_layers.contains(&l.uid))
                .cloned()
                .collect();
            let count = copied.len();
            session.clipboard_layers = copied;
            Ok(json!({ "copied": count }))
        })(),
        "edit.cut" => (|| {
            let comp_id = session.resolve_comp_id(None)?;
            let selected = session.selected_layers.clone();
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("No active comp")?;
            let mut cut = Vec::new();
            comp.layers.retain(|l| {
                if selected.contains(&l.uid) {
                    cut.push(l.clone());
                    false
                } else {
                    true
                }
            });
            let count = cut.len();
            session.clipboard_layers = cut;
            session.selected_layers.clear();
            Ok(json!({ "cut": count }))
        })(),
        "edit.copyExpressionOnly" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
            let path = get_str(p, "path").ok_or("edit.copyExpressionOnly requires 'path'")?;
            let comp = session.project.comp_by_id(comp_id).ok_or("Comp not found")?;
            let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
            let prop = layer.property_by_path(path).ok_or_else(|| format!("Property '{path}' not found"))?;
            session.clipboard_expression = prop.expression.clone();
            Ok(json!({ "expression": session.clipboard_expression }))
        })(),
        "edit.paste" => (|| {
            if session.clipboard_layers.is_empty() {
                return Err("Clipboard is empty".to_string());
            }
            let comp_id = session.resolve_comp_id(None)?;
            let mut pasted_ids = Vec::new();
            let mut clones = session.clipboard_layers.clone();
            for l in &mut clones {
                let uid = session.project.alloc_uid();
                l.uid = uid;
                l.name = format!("{} Copy", l.name);
                pasted_ids.push(uid);
            }
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("No active comp")?;
            for l in clones.into_iter().rev() {
                comp.layers.insert(0, l);
            }
            session.selected_layers = pasted_ids.clone();
            Ok(json!({ "pasted": pasted_ids }))
        })(),
        "edit.clear" | "edit.delete" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let targets: Vec<u64> = if p.contains_key("layer") {
                vec![session.resolve_layer_uid(comp_id, p.get("layer"))?]
            } else {
                session.selected_layers.clone()
            };
            if targets.is_empty() {
                return Err("No layer selected to delete".to_string());
            }
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("Comp not found")?;
            let before = comp.layers.len();
            comp.layers.retain(|l| !targets.contains(&l.uid));
            let removed = before - comp.layers.len();
            session.prune_selection();
            Ok(json!({ "deleted": removed }))
        })(),
        "edit.duplicate" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let targets: Vec<u64> = if p.contains_key("layer") {
                vec![session.resolve_layer_uid(comp_id, p.get("layer"))?]
            } else if !session.selected_layers.is_empty() {
                session.selected_layers.clone()
            } else {
                vec![session.resolve_layer_uid(comp_id, None)?]
            };
            let mut new_ids = Vec::new();
            for tid in targets {
                let orig = session
                    .project
                    .comp_by_id(comp_id)
                    .and_then(|c| c.layers.iter().position(|l| l.uid == tid).map(|i| (i, c.layers[i].clone())))
                    .ok_or("Layer not found")?;
                let new_uid = session.project.alloc_uid();
                let mut dup = orig.1;
                dup.uid = new_uid;
                dup.name = format!("{} 2", dup.name);
                let comp = session.project.comp_by_id_mut(comp_id).ok_or("Comp not found")?;
                comp.layers.insert(orig.0, dup);
                new_ids.push(new_uid);
            }
            session.selected_layers = new_ids.clone();
            Ok(json!({ "duplicated": new_ids }))
        })(),
        "edit.splitLayer" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let t = get_f64(p, "time").unwrap_or(session.current_time);
            let uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
            let (idx, orig) = {
                let comp = session.project.comp_by_id(comp_id).ok_or("Comp not found")?;
                let idx = comp.layers.iter().position(|l| l.uid == uid).ok_or("Layer not found")?;
                (idx, comp.layers[idx].clone())
            };
            if t <= orig.in_point || t >= orig.out_point {
                return Err(format!("Split time {t:.3}s is outside layer range [{:.3}, {:.3}]", orig.in_point, orig.out_point));
            }
            let new_uid = session.project.alloc_uid();
            let mut upper = orig;
            upper.uid = new_uid;
            upper.in_point = t;
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("Comp not found")?;
            comp.layers[idx].out_point = t;
            comp.layers.insert(idx, upper);
            session.selected_layers = vec![new_uid];
            Ok(json!({ "originalUid": uid, "newUid": new_uid, "splitTime": t }))
        })(),
        "edit.liftWorkArea" | "edit.extractWorkArea" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            let extract = id == "edit.extractWorkArea";
            let comp = session.project.comp_by_id_mut(comp_id).ok_or("Comp not found")?;
            let ws = comp.work_area_start;
            let we = ws + comp.work_area_duration;
            let dur = comp.work_area_duration;
            for l in &mut comp.layers {
                if l.in_point >= ws && l.out_point <= we {
                    l.enabled = false;
                } else if extract && l.in_point >= we {
                    l.in_point -= dur;
                    l.out_point -= dur;
                    l.start_time -= dur;
                }
            }
            Ok(json!({ "action": id, "workAreaStart": ws, "workAreaEnd": we }))
        })(),
        "edit.selectAll" => {
            if let Some(comp) = session.active_comp() {
                session.selected_layers = comp.layers.iter().map(|l| l.uid).collect();
            }
            Ok(json!({ "selected": session.selected_layers }))
        }
        "edit.deselectAll" => {
            session.selected_layers.clear();
            session.selected_properties.clear();
            Ok(json!({ "selected": [] }))
        }
        "edit.invertSelection" => {
            if let Some(comp) = session.active_comp() {
                let prev = session.selected_layers.clone();
                session.selected_layers = comp.layers.iter().map(|l| l.uid).filter(|u| !prev.contains(u)).collect();
            }
            Ok(json!({ "selected": session.selected_layers }))
        }
        "edit.selectLabelGroup" => {
            let target_label = get_u64(p, "label").map(|v| v as u8);
            if let Some(comp) = session.active_comp() {
                let lbl = target_label.or_else(|| {
                    session.selected_layers.first().and_then(|u| comp.layer_by_id(*u)).map(|l| l.label)
                }).unwrap_or(1);
                session.selected_layers = comp.layers.iter().filter(|l| l.label == lbl).map(|l| l.uid).collect();
            }
            Ok(json!({ "selected": session.selected_layers }))
        }
        "edit.purgeAllMemory" => {
            for item in &mut session.project.items {
                if let ProjectItem::Footage(f) = item {
                    f.cached_image = None;
                    f.cached_audio = None;
                }
            }
            session.snapshot_frame = None;
            session.purge_frame_cache();
            Ok(json!({ "purged": "all" }))
        }
        "edit.purgeImageCache" => {
            for item in &mut session.project.items {
                if let ProjectItem::Footage(f) = item {
                    f.cached_image = None;
                }
            }
            session.snapshot_frame = None;
            session.purge_frame_cache();
            Ok(json!({ "purged": "imageCache" }))
        }
        "edit.purgeDiskCache" => Ok(json!({ "purged": "diskCache" })),
        "edit.purgeUndo" => {
            session.history.clear();
            Ok(json!({ "purged": "undo" }))
        }
        "edit.templates.renderSettings" => Ok(json!({ "templates": session.project.render_settings_templates })),
        "edit.templates.outputModule" => Ok(json!({ "templates": session.project.output_module_templates })),
        "edit.editOriginal" => (|| {
            let id_val = get_u64(p, "item").or_else(|| get_u64(p, "id"));
            let path = id_val.and_then(|fid| session.project.footage_by_id(fid)).map(|f| f.path.display().to_string());
            Ok(json!({ "path": path }))
        })(),
        "edit.history" => Ok(json!({
            "canUndo": session.can_undo(),
            "canRedo": session.can_redo(),
            "undoLen": session.history.undo_len(),
            "redoLen": session.history.redo_len(),
            "undoLabel": session.history.undo_label(),
            "redoLabel": session.history.redo_label(),
        })),

        // ---- PROJECT ----
        "project.summary" => Ok(session.summary_json()),
        "project.newFolder" => {
            let id = session.project.alloc_uid();
            let name = get_str(p, "name").unwrap_or("New Folder").to_string();
            session.project.add_item(ProjectItem::Folder(FolderItem {
                id,
                name: name.clone(),
                children: Vec::new(),
                comment: String::new(),
                label: 2,
            }));
            Ok(json!({ "id": id, "name": name }))
        }
        "project.deleteItem" => (|| {
            let id_val = get_u64(p, "id").ok_or("project.deleteItem requires 'id'")?;
            session.project.remove_item(id_val).ok_or_else(|| format!("Project item {id_val} not found"))?;
            Ok(json!({ "deleted": id_val }))
        })(),
        "project.renameItem" => (|| {
            let id_val = get_u64(p, "id").ok_or("project.renameItem requires 'id'")?;
            let name = get_str(p, "name").ok_or("project.renameItem requires 'name'")?.to_string();
            let item = session.project.item_by_id_mut(id_val).ok_or("Project item not found")?;
            match item {
                ProjectItem::Comp(c) => c.name = name.clone(),
                ProjectItem::Footage(f) => f.name = name.clone(),
                ProjectItem::Folder(f) => f.name = name.clone(),
                ProjectItem::Solid(s) => s.name = name.clone(),
            }
            Ok(json!({ "id": id_val, "name": name }))
        })(),
        "project.duplicateItem" => (|| {
            let id_val = get_u64(p, "id").ok_or("project.duplicateItem requires 'id'")?;
            let orig = session.project.item_by_id(id_val).cloned().ok_or("Project item not found")?;
            let new_id = session.project.alloc_uid();
            let dup = match orig {
                ProjectItem::Comp(mut c) => { c.id = new_id; c.name = format!("{} 2", c.name); ProjectItem::Comp(c) }
                ProjectItem::Footage(mut f) => { f.id = new_id; f.name = format!("{} 2", f.name); ProjectItem::Footage(f) }
                ProjectItem::Folder(mut f) => { f.id = new_id; f.name = format!("{} 2", f.name); ProjectItem::Folder(f) }
                ProjectItem::Solid(mut s) => { s.id = new_id; s.name = format!("{} 2", s.name); ProjectItem::Solid(s) }
            };
            session.project.add_item(dup);
            Ok(json!({ "id": new_id }))
        })(),
        "project.setLabel" => (|| {
            let id_val = get_u64(p, "id").ok_or("project.setLabel requires 'id'")?;
            let label = get_u64(p, "label").ok_or("project.setLabel requires 'label'")? as u8;
            let item = session.project.item_by_id_mut(id_val).ok_or("Item not found")?;
            match item {
                ProjectItem::Comp(c) => c.label = label,
                ProjectItem::Footage(f) => f.label = label,
                ProjectItem::Folder(f) => f.label = label,
                ProjectItem::Solid(s) => s.label = label,
            }
            Ok(json!({ "id": id_val, "label": label }))
        })(),
        "project.setComment" => (|| {
            let id_val = get_u64(p, "id").ok_or("project.setComment requires 'id'")?;
            let comment = get_str(p, "comment").unwrap_or("").to_string();
            let item = session.project.item_by_id_mut(id_val).ok_or("Item not found")?;
            match item {
                ProjectItem::Comp(c) => c.comment = comment.clone(),
                ProjectItem::Footage(f) => f.comment = comment.clone(),
                ProjectItem::Folder(f) => f.comment = comment.clone(),
                ProjectItem::Solid(s) => s.comment = comment.clone(),
            }
            Ok(json!({ "id": id_val, "comment": comment }))
        })(),
        "project.setBitsPerChannel" => (|| {
            let bits = get_u64(p, "bits").ok_or("project.setBitsPerChannel requires 'bits'")? as u8;
            session.project.set_bits_per_channel(bits)?;
            Ok(json!({ "bitsPerChannel": bits }))
        })(),
        "project.setColorSpace" => (|| {
            let cs = get_str(p, "colorSpace").ok_or("project.setColorSpace requires 'colorSpace'")?;
            session.project.color_space = ColorSpace::from_name(cs).ok_or_else(|| format!("Unknown color space '{cs}'"))?;
            Ok(json!({ "colorSpace": session.project.color_space.name() }))
        })(),
        "project.moveToFolder" => (|| {
            let item_id = get_u64(p, "id").ok_or("Requires 'id'")?;
            let folder_id = get_u64(p, "folder").ok_or("Requires 'folder'")?;
            let folder = session.project.item_by_id_mut(folder_id).ok_or("Folder not found")?;
            if let ProjectItem::Folder(f) = folder {
                if !f.children.contains(&item_id) {
                    f.children.push(item_id);
                }
                Ok(json!({ "folder": folder_id, "children": f.children }))
            } else {
                Err("Target item is not a folder".to_string())
            }
        })(),
        "project.interpretFootage" => (|| {
            let id_val = get_u64(p, "id").ok_or("Requires 'id'")?;
            let f = session.project.footage_by_id_mut(id_val).ok_or("Footage not found")?;
            if let Some(fps) = get_f64(p, "fps") {
                f.frame_rate = FrameRate::from_f64(fps);
            }
            if let Some(seq) = get_bool(p, "isSequence") {
                f.is_sequence = seq;
            }
            Ok(json!({ "id": id_val, "fps": f.frame_rate.as_f64(), "isSequence": f.is_sequence }))
        })(),
        "project.findMissingFootage" | "footage.check" => {
            let mut missing = Vec::new();
            for item in &session.project.items {
                if let ProjectItem::Footage(f) = item {
                    let ok = f.cached_image.is_some()
                        || f.cached_audio.is_some()
                        || f.data_json.is_some()
                        || session.io.check_read(f.active_path()).map(|p| p.exists()).unwrap_or(false);
                    if !ok {
                        missing.push(json!({ "id": f.id, "name": f.name, "path": f.active_path().display().to_string() }));
                    }
                }
            }
            Ok(json!({ "missing": missing, "count": missing.len() }))
        }
        "project.findUnusedFootage" => {
            let mut used = std::collections::HashSet::new();
            for comp in session.project.comps() {
                for l in &comp.layers {
                    if let Some(sid) = l.source_id { used.insert(sid); }
                }
            }
            let unused: Vec<Value> = session.project.items.iter().filter_map(|it| match it {
                ProjectItem::Footage(f) if !used.contains(&f.id) => Some(json!({"id": f.id, "name": f.name})),
                _ => None,
            }).collect();
            Ok(json!({ "unused": unused, "count": unused.len() }))
        }
        "project.columnWidth" => (|| {
            let col = get_str(p, "column").ok_or("project.columnWidth requires 'column'")?.to_string();
            let width = if let Some(w) = get_f64(p, "width") {
                let wf = w.clamp(24.0, 800.0) as f32;
                session.ui_state.project_column_widths.insert(col.clone(), wf);
                wf
            } else {
                session.ui_state.project_column_widths.remove(&col);
                100.0
            };
            Ok(json!({ "column": col, "width": width }))
        })(),
        "project.moveColumn" => (|| {
            let col = get_str(p, "column").ok_or("project.moveColumn requires 'column'")?.to_string();
            let before = get_str(p, "before");
            session.ui_state.project_columns.retain(|c| c != &col);
            if let Some(b) = before
                && let Some(idx) = session.ui_state.project_columns.iter().position(|c| c == b)
            {
                session.ui_state.project_columns.insert(idx, col);
            } else {
                session.ui_state.project_columns.push(col);
            }
            Ok(json!({ "order": session.ui_state.project_columns }))
        })(),
        "project.sort" => {
            let by = get_str(p, "by").unwrap_or("name");
            match by {
                "kind" | "type" => session.project.items.sort_by(|a, b| a.kind_name().cmp(b.kind_name()).then(a.name().cmp(b.name()))),
                _ => session.project.items.sort_by(|a, b| a.name().to_lowercase().cmp(&b.name().to_lowercase())),
            }
            Ok(json!({ "sortedBy": by, "count": session.project.items.len() }))
        }
        "project.search" => {
            let q = get_str(p, "query").unwrap_or("").to_lowercase();
            let matches: Vec<Value> = session
                .project
                .items
                .iter()
                .filter(|it| q.is_empty() || it.name().to_lowercase().contains(&q))
                .map(|it| json!({ "id": it.id(), "name": it.name(), "kind": it.kind_name() }))
                .collect();
            Ok(json!({ "items": matches, "count": matches.len() }))
        }
        "project.listItems" => {
            let items: Vec<Value> = session
                .project
                .items
                .iter()
                .map(|it| json!({ "id": it.id(), "name": it.name(), "kind": it.kind_name() }))
                .collect();
            Ok(json!({ "items": items, "count": items.len() }))
        }
        "project.selectItem" | "project.openItem" => (|| {
            let id_val = get_u64(p, "id").ok_or("Requires 'id'")?;
            if session.project.comp_by_id(id_val).is_some() {
                session.project.active_comp_id = Some(id_val);
            }
            let item = session.project.item_by_id(id_val).ok_or("Project item not found")?;
            Ok(json!({ "id": id_val, "name": item.name(), "kind": item.kind_name() }))
        })(),
        "project.setName" => (|| {
            let name = get_str(p, "name").ok_or("project.setName requires 'name'")?;
            session.project.name = name.to_string();
            Ok(json!({ "name": session.project.name }))
        })(),
        "project.setActiveComp" => (|| {
            let comp_id = session.resolve_comp_id(p.get("comp"))?;
            session.project.active_comp_id = Some(comp_id);
            let name = session.project.comp_by_id(comp_id).map(|c| c.name.clone()).unwrap_or_default();
            Ok(json!({ "compId": comp_id, "name": name }))
        })(),

        // ---- FOOTAGE ----
        "footage.reloadChanged" => {
            let mut count = 0usize;
            for item in &mut session.project.items {
                if let ProjectItem::Footage(f) = item
                    && let Ok(bytes) = session.io.read_bytes(f.active_path())
                    && let Some(ext) = f.active_path().extension().and_then(|e| e.to_str())
                    && let Ok(img) = decode_image_with_ext(&bytes, ext)
                {
                    f.width = img.width;
                    f.height = img.height;
                    f.cached_image = Some(img);
                    count += 1;
                }
            }
            Ok(json!({ "reloaded": count }))
        }
        "footage.info" => (|| {
            let id_val = get_u64(p, "id").ok_or("footage.info requires 'id'")?;
            let f = session.project.footage_by_id(id_val).ok_or("Footage not found")?;
            Ok(json!({
                "id": f.id,
                "name": f.name,
                "path": f.path.display().to_string(),
                "proxyPath": f.proxy_path.as_ref().map(|x| x.display().to_string()),
                "useProxy": f.use_proxy,
                "width": f.width,
                "height": f.height,
                "fps": f.frame_rate.as_f64(),
                "isSequence": f.is_sequence,
                "hasAudio": f.has_audio,
            }))
        })(),
        "footage.toggleProxy" => (|| {
            let id_val = get_u64(p, "id").ok_or("footage.toggleProxy requires 'id'")?;
            let f = session.project.footage_by_id_mut(id_val).ok_or("Footage not found")?;
            f.use_proxy = get_bool(p, "useProxy").unwrap_or(!f.use_proxy);
            Ok(json!({ "id": id_val, "useProxy": f.use_proxy }))
        })(),
        "footage.setFrameRate" => (|| {
            let id_val = get_u64(p, "id").ok_or("Requires 'id'")?;
            let fps = get_f64(p, "fps").ok_or("Requires 'fps'")?;
            let f = session.project.footage_by_id_mut(id_val).ok_or("Footage not found")?;
            f.frame_rate = FrameRate::from_f64(fps);
            Ok(json!({ "id": id_val, "fps": f.frame_rate.as_f64() }))
        })(),
        "footage.setAlphaMode" => (|| {
            let id_val = get_u64(p, "id").ok_or("Requires 'id'")?;
            let mode = get_str(p, "mode").unwrap_or("straight");
            let f = session.project.footage_by_id_mut(id_val).ok_or("Footage not found")?;
            f.comment = format!("alpha:{mode}");
            Ok(json!({ "id": id_val, "alphaMode": mode }))
        })(),
        "footage.list" => {
            let list: Vec<Value> = session
                .project
                .items
                .iter()
                .filter_map(|it| match it {
                    ProjectItem::Footage(f) => Some(json!({
                        "id": f.id, "name": f.name, "path": f.path.display().to_string(),
                        "width": f.width, "height": f.height, "useProxy": f.use_proxy
                    })),
                    _ => None,
                })
                .collect();
            Ok(json!({ "footage": list, "count": list.len() }))
        }

        // ---- APP / COMMAND / EDITOR / JOBS / PREFS / SHORTCUTS ----
        "app.capabilities" => Ok(session.capabilities_json()),
        "app.version" => Ok(json!({ "app": "RattleFX", "version": env!("CARGO_PKG_VERSION") })),
        "app.about" => Ok(json!({
            "app": "RattleFX",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "32-bit float HDR Motion Graphics & VFX Compositing Studio in Pure Rust",
        })),
        "app.quit" => Ok(json!({ "quitRequested": true, "force": get_bool(p, "force").unwrap_or(false) })),
        "app.checkForUpdates" => Ok(json!({ "upToDate": true, "version": env!("CARGO_PKG_VERSION") })),
        "app.openShowcase" => (|| {
            let kind_str = get_str(p, "kind").ok_or("app.openShowcase requires 'kind'")?;
            let kind = ShowcaseKind::from_name(kind_str)
                .ok_or_else(|| format!("Unknown showcase '{kind_str}' (expected title|particles|3d|lottie)"))?;
            session.project = build_showcase(kind);
            session.history.clear();
            session.current_time = kind.default_preview_time();
            session.dirty = false;
            session.selected_layers = session.active_comp().and_then(|c| c.layers.first()).map(|l| vec![l.uid]).unwrap_or_default();
            Ok(json!({ "showcase": kind.display_name(), "slug": kind.slug(), "time": session.current_time }))
        })(),
        "command.list" => {
            let filter = get_str(p, "filter").map(|s| s.to_ascii_lowercase());
            let include_schemas = get_bool(p, "schemas").unwrap_or(false);
            let compact = get_bool(p, "compact").unwrap_or(false);
            let items: Vec<Value> = command_catalog_slice()
                .iter()
                .filter(|c| {
                    if let Some(ref flt) = filter {
                        c.id.to_ascii_lowercase().contains(flt)
                            || c.label.to_ascii_lowercase().contains(flt)
                            || c.menu.to_ascii_lowercase().contains(flt)
                    } else {
                        true
                    }
                })
                .map(|c| {
                    if compact {
                        json!({ "id": c.id, "label": c.label })
                    } else if include_schemas {
                        json!({
                            "id": c.id,
                            "label": c.label,
                            "menu": c.menu,
                            "shortcut": c.shortcut,
                            "description": c.description,
                            "params": c.params_schema,
                            "enabled": true,
                            "why": Value::Null,
                        })
                    } else {
                        json!({
                            "id": c.id,
                            "label": c.label,
                            "menu": c.menu,
                            "shortcut": c.shortcut,
                            "description": c.description,
                            "enabled": true,
                        })
                    }
                })
                .collect();
            Ok(json!({ "commands": items, "count": items.len() }))
        }
        "command.describe" => (|| {
            let cmd_id = get_str(p, "command")
                .or_else(|| get_str(p, "id"))
                .ok_or("command.describe requires 'command'")?;
            let spec = find_command(cmd_id).ok_or_else(|| format!("Unknown command '{cmd_id}'"))?;
            Ok(serde_json::to_value(spec).unwrap_or(Value::Null))
        })(),
        "command.search" => {
            let q = get_str(p, "query").unwrap_or("").to_ascii_lowercase();
            let hits: Vec<Value> = command_catalog_slice()
                .iter()
                .filter(|c| {
                    c.id.to_ascii_lowercase().contains(&q)
                        || c.label.to_ascii_lowercase().contains(&q)
                        || c.description.to_ascii_lowercase().contains(&q)
                })
                .map(|c| json!({ "id": c.id, "label": c.label, "menu": c.menu, "shortcut": c.shortcut }))
                .collect();
            Ok(json!({ "commands": hits, "count": hits.len() }))
        }
        "editor.state" => Ok(json!({
            "activeCompId": session.project.active_comp_id,
            "activeCompName": session.active_comp().map(|c| c.name.as_str()),
            "currentTime": session.current_time,
            "selectedLayers": session.selected_layers,
            "selectedProperties": session.selected_properties,
            "activeCameraView": session.active_camera_view,
            "resolutionScale": session.resolution_scale,
            "showWireframes": session.show_wireframes,
            "playing": session.playing,
            "dirty": session.dirty,
            "lastRenderMs": session.last_render_ms,
            "canUndo": session.can_undo(),
            "canRedo": session.can_redo(),
            "ui": session.ui_state,
        })),
        "editor.selectLayers" => {
            let ids: Vec<u64> = p
                .get("layers")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_u64()).collect())
                .unwrap_or_default();
            session.selected_layers = ids.clone();
            Ok(json!({ "selectedLayers": ids }))
        }
        "editor.selectProperties" => {
            let ids: Vec<u64> = p
                .get("properties")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_u64()).collect())
                .unwrap_or_default();
            session.selected_properties = ids.clone();
            Ok(json!({ "selectedProperties": ids }))
        }
        "editor.clearSelection" => {
            session.selected_layers.clear();
            session.selected_properties.clear();
            Ok(json!({ "cleared": true }))
        }
        "editor.consoleLog" => Ok(json!({ "lines": session.console_log, "count": session.console_log.len() })),
        "editor.clearConsole" => {
            session.console_log.clear();
            Ok(json!({ "cleared": true }))
        }
        "jobs.list" => Ok(json!({ "jobs": session.jobs, "count": session.jobs.len() })),
        "jobs.cancel" => {
            let target = get_u64(p, "id");
            for j in &mut session.jobs {
                if target.is_none() || target == Some(j.id) {
                    j.status = "cancelled".to_string();
                }
            }
            session.request_render_cancel();
            Ok(json!({ "cancelled": true }))
        }
        "jobs.clearCompleted" => {
            session.jobs.retain(|j| j.status == "running");
            Ok(json!({ "remaining": session.jobs.len() }))
        }
        "prefs.get" => (|| {
            let key = get_str(p, "key").ok_or("prefs.get requires 'key'")?;
            Ok(json!({ "key": key, "value": session.prefs.get(key).cloned().unwrap_or(Value::Null) }))
        })(),
        "prefs.set" => (|| {
            let key = get_str(p, "key").ok_or("prefs.set requires 'key'")?;
            let val = p.get("value").cloned().ok_or("prefs.set requires 'value'")?;
            if session.io.is_confined() && key == "footage.autoReload" && val.as_bool() == Some(true) {
                return Err("prefs.set cannot enable Automatically Reload Footage while confined".to_string());
            }
            session.prefs.insert(key.to_string(), val.clone());
            Ok(json!({ "key": key, "value": val }))
        })(),
        "prefs.reset" => {
            session.prefs.clear();
            Ok(json!({ "reset": true }))
        }
        "prefs.list" => Ok(json!({ "prefs": session.prefs })),
        "prefs.autoSave" => {
            if let Some(en) = get_bool(p, "enabled") {
                session.prefs.insert("autoSave.enabled".to_string(), json!(en));
            }
            if let Some(mins) = get_u64(p, "intervalMinutes") {
                session.prefs.insert("autoSave.intervalMinutes".to_string(), json!(mins));
            }
            Ok(json!({
                "enabled": session.prefs.get("autoSave.enabled"),
                "intervalMinutes": session.prefs.get("autoSave.intervalMinutes"),
            }))
        }
        "prefs.memory" => {
            if let Some(mb) = get_u64(p, "ramCacheMb") {
                session.prefs.insert("memory.ramCacheMb".to_string(), json!(mb));
            }
            Ok(json!({ "ramCacheMb": session.prefs.get("memory.ramCacheMb") }))
        }
        "prefs.display" => {
            if let Some(hw) = get_bool(p, "hardwareAccelerate") {
                session.prefs.insert("display.hardwareAccelerate".to_string(), json!(hw));
            }
            Ok(json!({ "hardwareAccelerate": session.prefs.get("display.hardwareAccelerate") }))
        }
        "shortcuts.list" => {
            let mut map = Map::new();
            for c in command_catalog_slice() {
                if !c.shortcut.is_empty() {
                    map.insert(c.id.clone(), json!(c.shortcut));
                }
            }
            for (k, v) in &session.shortcuts {
                map.insert(k.clone(), json!(v));
            }
            Ok(json!({ "shortcuts": map }))
        }
        "shortcuts.set" => (|| {
            let cmd_id = get_str(p, "command").ok_or("shortcuts.set requires 'command'")?;
            let sc = get_str(p, "shortcut").ok_or("shortcuts.set requires 'shortcut'")?;
            session.shortcuts.insert(cmd_id.to_string(), sc.to_string());
            Ok(json!({ "command": cmd_id, "shortcut": sc }))
        })(),
        "shortcuts.reset" => {
            session.shortcuts.clear();
            Ok(json!({ "reset": true }))
        }
        "shortcuts.export" => Ok(json!({ "bindings": session.shortcuts })),
        "shortcuts.import" => (|| {
            let bindings = p.get("bindings").and_then(|v| v.as_object()).ok_or("shortcuts.import requires 'bindings' object")?;
            for (k, v) in bindings {
                if let Some(s) = v.as_str() {
                    session.shortcuts.insert(k.clone(), s.to_string());
                }
            }
            Ok(json!({ "imported": bindings.len() }))
        })(),
        _ => return None,
    };
    let _ = get_usize;
    Some(res)
}

fn import_single_file(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let path_str = get_str(p, "path").ok_or("file.import requires 'path'")?;
    let resolved = session.io.check_read(path_str)?;
    let ext = resolved
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = get_str(p, "name")
        .map(String::from)
        .unwrap_or_else(|| {
            resolved
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported")
                .to_string()
        });

    let bytes = session.io.read_bytes(&resolved)?;
    match ext.as_str() {
        "svg" => {
            let text = String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 SVG: {e}"))?;
            let comp_id = session.resolve_comp_id(None)?;
            let dur = session.project.comp_by_id(comp_id).map(|c| c.duration).unwrap_or(10.0);
            let uid = session.project.alloc_uid();
            let layer = import_svg_as_shape_layer(&text, uid, &name, dur)?;
            session.project.comp_by_id_mut(comp_id).ok_or("No active comp")?.layers.insert(0, layer);
            Ok(json!({ "kind": "svg", "layerUid": uid, "name": name }))
        }
        "psd" => {
            let comp_id = session.project.alloc_uid();
            let base_uid = session.project.next_uid;
            let psd = import_psd_as_comp(&bytes, comp_id, &name, base_uid, 10.0)?;
            for f in psd.footage_items {
                session.project.add_item(ProjectItem::Footage(f));
            }
            session.project.add_comp(psd.comp);
            Ok(json!({ "kind": "psd", "compId": comp_id, "name": name }))
        }
        "lottie" => {
            let rep = import_dotlottie(&bytes, session.project.next_uid)?;
            let cid = rep.comp.id;
            for pc in rep.precomps { session.project.add_comp(pc); }
            session.project.add_comp(rep.comp);
            Ok(json!({ "kind": "dotlottie", "compId": cid, "name": name }))
        }
        "wav" | "aif" | "aiff" => {
            let clip = if ext == "wav" { read_wav(&bytes)? } else { read_aiff(&bytes)? };
            let id = session.project.alloc_uid();
            let mut item = FootageItem::new(id, name.clone(), resolved, FootageKind::Audio);
            item.duration = clip.duration_secs();
            item.has_audio = true;
            item.cached_audio = Some(clip);
            session.project.add_item(ProjectItem::Footage(item));
            Ok(json!({ "kind": "audio", "id": id, "name": name }))
        }
        "json" => {
            let text = String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 JSON: {e}"))?;
            let parsed: Value = serde_json::from_str(&text).map_err(|e| format!("Invalid JSON: {e}"))?;
            let id = session.project.alloc_uid();
            let mut item = FootageItem::new(id, name.clone(), resolved, FootageKind::Data);
            item.data_json = Some(parsed);
            session.project.add_item(ProjectItem::Footage(item));
            Ok(json!({ "kind": "data", "id": id, "name": name }))
        }
        "obj" | "stl" => {
            let id = session.project.alloc_uid();
            let item = FootageItem::new(id, name.clone(), resolved, FootageKind::Model3D);
            session.project.add_item(ProjectItem::Footage(item));
            Ok(json!({ "kind": "model3d", "id": id, "name": name }))
        }
        _ => {
            let id = session.project.alloc_uid();
            let kind = if matches!(ext.as_str(), "mp4" | "mov" | "webm") {
                FootageKind::Video
            } else {
                FootageKind::Still
            };
            let mut item = FootageItem::new(id, name.clone(), resolved, kind);
            item.is_sequence = get_bool(p, "asSequence").unwrap_or(false);
            if let Ok(img) = decode_image_with_ext(&bytes, &ext) {
                item.width = img.width;
                item.height = img.height;
                item.cached_image = Some(img);
            }
            let w = item.width;
            let h = item.height;
            session.project.add_item(ProjectItem::Footage(item));
            Ok(json!({ "kind": "footage", "id": id, "name": name, "width": w, "height": h }))
        }
    }
}
