//! Render Queue, Single-Frame/Contact-Sheet Render, Export, ExtendScript/ScriptUI,
//! Tool selection, and Media Browser commands (`renderQueue.*`, `render.*`, `script.*`,
//! `scriptui.*`, `tool.*`, `mediaBrowser.*`).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::aep::export_aep;
use crate::compositor::RenderOptions;
use crate::export::{
    ExrWriteOptions, encode_bmp, encode_jpeg, encode_png, encode_radiance_hdr, encode_tga,
    encode_tiff, write_exr_frame,
};
use crate::expr::evaluate_expression;
use crate::lottie::{export_comp_to_dotlottie, export_comp_to_lottie};
use crate::model::{
    ColorSpace, FrameRate, OutputChannels, OutputFormat, OutputModule, PostRenderAction,
    RenderQuality, RenderQueueItem, RenderResolution, RenderStatus, TimeSpan,
};
use crate::render_queue::{
    RenderQueueOptions, check_queue_conflicts, next_available_output_path, run_render_queue,
};
use crate::script::run_script;
use crate::session::{
    RenderProgressSnapshot, StudioSession, build_contact_sheet, scale_image_max_side,
};

use super::{
    CommandSpec, cmd, empty_schema, get_bool, get_f64, get_str, get_u64, get_usize,
    prop_value_to_json,
};

pub fn catalog() -> Vec<CommandSpec> {
    vec![
        // Render Queue (18)
        cmd("renderQueue.add", "Add to Render Queue", "Composition", "Ctrl+M", "Add a composition to the Render Queue with safe auto-numbered output path.", json!({"type":"object","properties":{"comp":{},"output":{"type":"string"},"outputPath":{"type":"string"},"format":{"type":"string"}}})),
        cmd("renderQueue.addComp", "Add Comp to Render Queue", "Composition", "", "Add a composition to the Render Queue (UI alias).", json!({"type":"object","properties":{"comp":{},"output":{"type":"string"},"format":{"type":"string"}}})),
        cmd("renderQueue.remove", "Remove Render Queue Item", "Composition", "", "Remove an item from the Render Queue by id or index.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("renderQueue.duplicate", "Duplicate Render Queue Item", "Composition", "", "Duplicate a Render Queue item with a non-colliding output path.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
        cmd("renderQueue.clear", "Clear Render Queue", "Composition", "", "Clear all items (or only completed items when completedOnly=true).", json!({"type":"object","properties":{"completedOnly":{"type":"boolean"}}})),
        cmd("renderQueue.list", "List Render Queue", "Composition", "", "List all items in the Render Queue with status, outputs, and conflict diagnostics.", empty_schema()),
        cmd("renderQueue.setOutput", "Set Render Output Path", "Composition", "", "Set the destination path on a Render Queue item's output module.", json!({"type":"object","required":["id","path"],"properties":{"id":{"type":"integer"},"moduleIndex":{"type":"integer"},"path":{"type":"string"}}})),
        cmd("renderQueue.setFormat", "Set Render Output Format", "Composition", "", "Set the OutputFormat on a Render Queue item's output module.", json!({"type":"object","required":["id","format"],"properties":{"id":{"type":"integer"},"moduleIndex":{"type":"integer"},"format":{"type":"string"}}})),
        cmd("renderQueue.setStatus", "Set Render Queue Item Status", "Composition", "", "Toggle a Render Queue item between Queued and Unqueued.", json!({"type":"object","required":["id","status"],"properties":{"id":{"type":"integer"},"status":{"type":"string"}}})),
        cmd("renderQueue.setRenderSettings", "Edit Render Settings", "Composition", "", "Configure quality, resolution, timeSpan, fps, motionBlur, or skipExistingFiles on a queue item.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"},"template":{"type":"string"},"quality":{"type":"string"},"resolution":{"type":"string"},"timeSpan":{},"fps":{"type":"number"},"motionBlur":{"type":"boolean"},"skipExistingFiles":{"type":"boolean"},"useProxies":{"type":"boolean"}}})),
        cmd("renderQueue.setOutputModule", "Edit Output Module", "Composition", "", "Configure format, channels, bitDepth, quality, audio, colorSpace, or postRenderAction.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"},"moduleIndex":{"type":"integer"},"template":{"type":"string"},"format":{"type":"string"},"channels":{"type":"string"},"bitDepth":{"type":"integer"},"quality":{"type":"integer"},"premultiplied":{"type":"boolean"},"includeAudio":{"type":"boolean"},"colorSpace":{"type":"string"},"postRenderAction":{"type":"string"}}})),
        cmd("renderQueue.addOutputModule", "Add Output Module", "Composition", "", "Attach an additional Output Module to a Render Queue item.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"},"path":{"type":"string"},"format":{"type":"string"}}})),
        cmd("renderQueue.removeOutputModule", "Remove Output Module", "Composition", "", "Remove an Output Module by index from a Render Queue item.", json!({"type":"object","required":["id","moduleIndex"],"properties":{"id":{"type":"integer"},"moduleIndex":{"type":"integer"}}})),
        cmd("renderQueue.render", "Render Queue", "Composition", "", "Execute all queued items in the Render Queue with source protection and pure-Rust codecs.", json!({"type":"object","properties":{"allowMissing":{"type":"boolean"}}})),
        cmd("renderQueue.stop", "Stop Render Queue", "Composition", "", "Request cooperative cancellation of any active render.", empty_schema()),
        cmd("renderQueue.progress", "Render Queue Progress", "Composition", "", "Return current or latest render progress snapshot.", empty_schema()),
        cmd("renderQueue.checkConflicts", "Check Render Queue Conflicts", "Composition", "", "Run Render Source Protection and Duplicate Destination checks across the queue.", empty_schema()),
        cmd("renderQueue.exportFormats", "List Export Formats", "Composition", "", "List all 17 supported pure-Rust output formats.", empty_schema()),
        cmd("renderQueue.autoName", "Compute Auto-Numbered Output Path", "Composition", "", "Compute the next non-colliding output path for a composition and format.", json!({"type":"object","properties":{"comp":{},"format":{"type":"string"},"dir":{"type":"string"}}})),

        // Direct Render & Export (8)
        cmd("render.frame", "Render Frame", "Composition", "", "Render a single composition frame at time, optionally scaling and saving to disk or returning base64 PNG.", json!({"type":"object","properties":{"comp":{},"time":{"type":"number"},"maxSide":{"type":"integer"},"path":{"type":"string"},"format":{"type":"string"},"includeBase64":{"type":"boolean"}}})),
        cmd("render.contactSheet", "Render Contact Sheet", "Composition", "", "Render multiple frame times into a labeled grid contact sheet PNG.", json!({"type":"object","properties":{"comp":{},"times":{"type":"array","items":{"type":"number"}},"count":{"type":"integer"},"start":{"type":"number"},"end":{"type":"number"},"columns":{"type":"integer"},"maxSide":{"type":"integer"},"path":{"type":"string"},"includeBase64":{"type":"boolean"}}})),
        cmd("render.saveStill", "Save Frame As Still", "Composition", "", "Render a frame and write PNG, JPEG, OpenEXR, TIFF, TGA, BMP, or HDR to disk.", json!({"type":"object","required":["path"],"properties":{"comp":{},"time":{"type":"number"},"path":{"type":"string"},"format":{"type":"string"},"quality":{"type":"integer"}}})),
        cmd("render.exportLottie", "Export Lottie JSON", "Composition", "", "Export a composition to Bodymovin/Lottie JSON.", json!({"type":"object","properties":{"comp":{},"path":{"type":"string"}}})),
        cmd("render.exportDotLottie", "Export dotLottie (.lottie)", "Composition", "", "Export a composition to a compressed .lottie archive.", json!({"type":"object","required":["path"],"properties":{"comp":{},"path":{"type":"string"}}})),
        cmd("render.exportAep", "Export After Effects (.aep)", "File", "", "Export the project to a binary RIFX .aep file.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("render.clearCache", "Clear Render Cache", "Edit", "", "Clear cached footage frames and viewer snapshot.", empty_schema()),
        cmd("render.preview", "Render Preview Frame", "Composition", "", "Render the active comp at CTI and report render latency.", empty_schema()),

        // ExtendScript & ScriptUI (8)
        cmd("script.run", "Run ExtendScript", "File", "", "Execute inline ExtendScript (.jsx) code against the live project.", json!({"type":"object","required":["code"],"properties":{"code":{"type":"string"}}})),
        cmd("script.runFile", "Run ExtendScript File", "File", "", "Load and execute an ExtendScript (.jsx) file from disk.", json!({"type":"object","required":["path"],"properties":{"path":{"type":"string"}}})),
        cmd("script.listWindows", "List ScriptUI Windows", "Window", "", "List ScriptUI windows created by scripts in this session.", empty_schema()),
        cmd("script.evalExpression", "Evaluate JS Expression", "Animation", "", "Evaluate a sandboxed JS expression on a layer/property at time.", json!({"type":"object","required":["code"],"properties":{"comp":{},"layer":{},"path":{"type":"string"},"code":{"type":"string"},"time":{"type":"number"}}})),
        cmd("script.clearWindows", "Clear ScriptUI Windows", "Window", "", "Close all recorded ScriptUI windows.", empty_schema()),
        cmd("scriptui.listWindows", "List ScriptUI Windows", "Window", "", "List all open ScriptUI window descriptors.", empty_schema()),
        cmd("scriptui.getWindow", "Inspect ScriptUI Window", "Window", "", "Return descriptor for a specific ScriptUI window by index or title.", json!({"type":"object","properties":{"index":{"type":"integer"},"title":{"type":"string"}}})),
        cmd("scriptui.closeWindow", "Close ScriptUI Window", "Window", "", "Close a ScriptUI window by index or title.", json!({"type":"object","properties":{"index":{"type":"integer"},"title":{"type":"string"}}})),

        // Media Browser (1)
        cmd("mediaBrowser.copySourcePath", "Copy Source File Path", "File", "", "Copy a footage item's source path to the session clipboard.", json!({"type":"object","required":["id"],"properties":{"id":{"type":"integer"}}})),
    ]
}

pub fn dispatch(
    session: &mut StudioSession,
    id: &str,
    p: &Map<String, Value>,
) -> Option<Result<Value, String>> {
    let res = match id {
        "renderQueue.add" | "renderQueue.addComp" => cmd_rq_add(session, p),
        "renderQueue.remove" => cmd_rq_remove(session, p),
        "renderQueue.duplicate" => cmd_rq_duplicate(session, p),
        "renderQueue.clear" => cmd_rq_clear(session, p),
        "renderQueue.list" => cmd_rq_list(session),
        "renderQueue.setOutput" => cmd_rq_set_output(session, p),
        "renderQueue.setFormat" => cmd_rq_set_format(session, p),
        "renderQueue.setStatus" => cmd_rq_set_status(session, p),
        "renderQueue.setRenderSettings" => cmd_rq_set_render_settings(session, p),
        "renderQueue.setOutputModule" => cmd_rq_set_output_module(session, p),
        "renderQueue.addOutputModule" => cmd_rq_add_output_module(session, p),
        "renderQueue.removeOutputModule" => cmd_rq_remove_output_module(session, p),
        "renderQueue.render" => cmd_rq_render(session, p),
        "renderQueue.stop" => {
            session.request_render_cancel();
            Ok(json!({ "stopped": true }))
        }
        "renderQueue.progress" => Ok(serde_json::to_value(&session.render_progress).unwrap_or(Value::Null)),
        "renderQueue.checkConflicts" => cmd_rq_check_conflicts(session),
        "renderQueue.exportFormats" => cmd_rq_export_formats(),
        "renderQueue.autoName" => cmd_rq_auto_name(session, p),

        "render.frame" => cmd_render_frame(session, p),
        "render.contactSheet" => cmd_render_contact_sheet(session, p),
        "render.saveStill" => cmd_render_save_still(session, p),
        "render.exportLottie" => cmd_render_export_lottie(session, p),
        "render.exportDotLottie" => cmd_render_export_dotlottie(session, p),
        "render.exportAep" => cmd_render_export_aep(session, p),
        "render.clearCache" => {
            for item in &mut session.project.items {
                if let crate::model::ProjectItem::Footage(f) = item {
                    f.cached_image = None;
                }
            }
            session.snapshot_frame = None;
            Ok(json!({ "cleared": true }))
        }
        "render.preview" => (|| {
            let frame = session.render_current_frame()?;
            Ok(json!({
                "width": frame.color.width,
                "height": frame.color.height,
                "renderMs": session.last_render_ms,
                "time": session.current_time,
            }))
        })(),

        "script.run" => cmd_script_run(session, p),
        "script.runFile" => cmd_script_run_file(session, p),
        "script.listWindows" | "scriptui.listWindows" => Ok(json!({
            "count": session.script_windows.len(),
            "windows": session.script_windows,
        })),
        "script.evalExpression" => cmd_script_eval_expression(session, p),
        "script.clearWindows" => {
            let count = session.script_windows.len();
            session.script_windows.clear();
            Ok(json!({ "closed": count }))
        }
        "scriptui.getWindow" => cmd_scriptui_get_window(session, p),
        "scriptui.closeWindow" => cmd_scriptui_close_window(session, p),

        "mediaBrowser.copySourcePath" => (|| {
            let item_id = get_u64(p, "id").ok_or("mediaBrowser.copySourcePath requires 'id'")?;
            let f = session
                .project
                .footage_by_id(item_id)
                .ok_or_else(|| format!("Footage {item_id} not found"))?;
            let path = f.active_path().display().to_string();
            session.clipboard_text = Some(path.clone());
            Ok(json!({ "id": item_id, "path": path }))
        })(),
        _ => return None,
    };
    Some(res)
}

fn default_output_for(session: &StudioSession, comp_name: &str, format: OutputFormat, dir: Option<&Path>) -> PathBuf {
    let safe_name: String = comp_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let stem = if safe_name.is_empty() { "Comp".to_string() } else { safe_name };
    let fname = if format.is_sequence() {
        format!("{stem}_[#####].{}", format.extension())
    } else {
        format!("{stem}.{}", format.extension())
    };
    let desired = match dir {
        Some(d) => d.join(&fname),
        None => session.io.default_output(&fname),
    };
    let protected = session.project.protected_source_paths();
    let reserved: Vec<PathBuf> = session
        .project
        .render_queue
        .iter()
        .flat_map(|item| item.output_modules.iter().map(|m| m.output_path.clone()))
        .collect();
    next_available_output_path(&desired, &protected, &reserved, None)
}

fn format_status(st: &RenderStatus) -> Value {
    match st {
        RenderStatus::Queued => json!("Queued"),
        RenderStatus::Unqueued => json!("Unqueued"),
        RenderStatus::Rendering => json!("Rendering"),
        RenderStatus::Done => json!("Done"),
        RenderStatus::Failed(msg) => json!({ "Failed": msg }),
        RenderStatus::Stopped => json!("Stopped"),
        RenderStatus::NeedsOutput => json!("NeedsOutput"),
    }
}

fn cmd_rq_add(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let comp_name = session
        .project
        .comp_by_id(comp_id)
        .ok_or("Composition not found")?
        .name
        .clone();
    let format = match get_str(p, "format") {
        Some(f) => OutputFormat::from_name(f).ok_or_else(|| format!("Unknown output format '{f}'"))?,
        None => OutputFormat::H264Mp4,
    };
    let out_path = if let Some(explicit) = get_str(p, "output").or_else(|| get_str(p, "outputPath")) {
        session.io.check_write(explicit)?
    } else {
        default_output_for(session, &comp_name, format, None)
    };
    let id = session.project.alloc_uid();
    let item = RenderQueueItem::new(id, comp_id, out_path.clone(), format);
    session.project.render_queue.push(item);
    Ok(json!({
        "id": id,
        "compId": comp_id,
        "compName": comp_name,
        "format": format.name(),
        "outputPath": out_path.display().to_string(),
        "queueCount": session.project.render_queue.len(),
    }))
}

fn find_rq_index(session: &StudioSession, id_or_idx: u64) -> Result<usize, String> {
    if let Some(pos) = session.project.render_queue.iter().position(|it| it.id == id_or_idx) {
        return Ok(pos);
    }
    if (id_or_idx as usize) < session.project.render_queue.len() {
        return Ok(id_or_idx as usize);
    }
    Err(format!("Render queue item {id_or_idx} not found"))
}

fn cmd_rq_remove(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.remove requires 'id'")?;
    let idx = find_rq_index(session, id)?;
    let removed = session.project.render_queue.remove(idx);
    Ok(json!({ "removedId": removed.id, "remaining": session.project.render_queue.len() }))
}

fn cmd_rq_duplicate(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.duplicate requires 'id'")?;
    let idx = find_rq_index(session, id)?;
    let new_id = session.project.alloc_uid();
    let mut dup = session.project.render_queue[idx].clone();
    dup.id = new_id;
    dup.status = RenderStatus::Queued;
    dup.progress = 0.0;
    let protected = session.project.protected_source_paths();
    let mut reserved: Vec<PathBuf> = session
        .project
        .render_queue
        .iter()
        .flat_map(|item| item.output_modules.iter().map(|m| m.output_path.clone()))
        .collect();
    for om in &mut dup.output_modules {
        let next = next_available_output_path(&om.output_path, &protected, &reserved, None);
        reserved.push(next.clone());
        om.output_path = next;
    }
    let out_paths: Vec<String> = dup.output_modules.iter().map(|m| m.output_path.display().to_string()).collect();
    session.project.render_queue.insert(idx + 1, dup);
    Ok(json!({ "id": new_id, "outputs": out_paths }))
}

fn cmd_rq_clear(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let completed_only = get_bool(p, "completedOnly").unwrap_or(false);
    let before = session.project.render_queue.len();
    if completed_only {
        session.project.render_queue.retain(|it| !matches!(it.status, RenderStatus::Done));
    } else {
        session.project.render_queue.clear();
    }
    let removed = before - session.project.render_queue.len();
    Ok(json!({ "removed": removed, "remaining": session.project.render_queue.len() }))
}

fn cmd_rq_list(session: &StudioSession) -> Result<Value, String> {
    let conflicts = check_queue_conflicts(&session.project, None);
    let items: Vec<Value> = session
        .project
        .render_queue
        .iter()
        .map(|it| {
            let comp_name = session
                .project
                .comp_by_id(it.comp_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| format!("<missing comp {}>", it.comp_id));
            let modules: Vec<Value> = it
                .output_modules
                .iter()
                .map(|m| {
                    json!({
                        "name": m.name,
                        "format": m.format.name(),
                        "extension": m.format.extension(),
                        "outputPath": m.output_path.display().to_string(),
                        "bitDepth": m.bit_depth,
                        "quality": m.quality,
                        "includeAudio": m.include_audio,
                    })
                })
                .collect();
            json!({
                "id": it.id,
                "compId": it.comp_id,
                "compName": comp_name,
                "status": format_status(&it.status),
                "progress": it.progress,
                "renderSettings": {
                    "name": it.render_settings.name,
                    "quality": format!("{:?}", it.render_settings.quality),
                    "resolution": format!("{:?}", it.render_settings.resolution),
                    "skipExistingFiles": it.render_settings.skip_existing_files,
                },
                "outputModules": modules,
                "conflict": conflicts.get(&it.id),
                "lastOutput": it.last_output.as_ref().map(|p| p.display().to_string()),
            })
        })
        .collect();
    Ok(json!({ "count": items.len(), "items": items }))
}

fn cmd_rq_set_output(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.setOutput requires 'id'")?;
    let path_str = get_str(p, "path").ok_or("renderQueue.setOutput requires 'path'")?;
    let resolved = session.io.check_write(path_str)?;
    let mod_idx = get_usize(p, "moduleIndex").unwrap_or(0);
    let idx = find_rq_index(session, id)?;
    let om = session.project.render_queue[idx]
        .output_modules
        .get_mut(mod_idx)
        .ok_or("Output module index out of range")?;
    om.output_path = resolved.clone();
    Ok(json!({ "id": id, "moduleIndex": mod_idx, "outputPath": resolved.display().to_string() }))
}

fn cmd_rq_set_format(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.setFormat requires 'id'")?;
    let fmt_str = get_str(p, "format").ok_or("renderQueue.setFormat requires 'format'")?;
    let fmt = OutputFormat::from_name(fmt_str).ok_or_else(|| format!("Unknown output format '{fmt_str}'"))?;
    let mod_idx = get_usize(p, "moduleIndex").unwrap_or(0);
    let idx = find_rq_index(session, id)?;
    let om = session.project.render_queue[idx]
        .output_modules
        .get_mut(mod_idx)
        .ok_or("Output module index out of range")?;
    om.format = fmt;
    Ok(json!({ "id": id, "moduleIndex": mod_idx, "format": fmt.name() }))
}

fn cmd_rq_set_status(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.setStatus requires 'id'")?;
    let status_str = get_str(p, "status").ok_or("renderQueue.setStatus requires 'status'")?;
    let idx = find_rq_index(session, id)?;
    let st = match status_str.to_ascii_lowercase().as_str() {
        "queued" => RenderStatus::Queued,
        "unqueued" => RenderStatus::Unqueued,
        "stopped" => RenderStatus::Stopped,
        _ => return Err(format!("Unsupported status '{status_str}' (use Queued, Unqueued, or Stopped)")),
    };
    session.project.render_queue[idx].status = st.clone();
    Ok(json!({ "id": id, "status": format_status(&st) }))
}

fn cmd_rq_set_render_settings(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.setRenderSettings requires 'id'")?;
    let idx = find_rq_index(session, id)?;
    let rs = &mut session.project.render_queue[idx].render_settings;
    if let Some(tpl) = get_str(p, "template") {
        if tpl.eq_ignore_ascii_case("draft") || tpl.eq_ignore_ascii_case("Draft Settings") {
            *rs = crate::model::RenderSettings::draft_settings();
        } else {
            *rs = crate::model::RenderSettings::best_settings();
        }
    }
    if let Some(q) = get_str(p, "quality") {
        rs.quality = match q.to_ascii_lowercase().as_str() {
            "draft" => RenderQuality::Draft,
            "wireframe" => RenderQuality::Wireframe,
            _ => RenderQuality::Best,
        };
    }
    if let Some(r) = get_str(p, "resolution") {
        rs.resolution = match r.to_ascii_lowercase().as_str() {
            "half" => RenderResolution::Half,
            "third" => RenderResolution::Third,
            "quarter" => RenderResolution::Quarter,
            _ => RenderResolution::Full,
        };
    }
    if let Some(ts) = p.get("timeSpan") {
        if let Some(s) = ts.as_str() {
            rs.time_span = if s.to_ascii_lowercase().contains("comp") {
                TimeSpan::LengthOfComp
            } else {
                TimeSpan::WorkArea
            };
        } else if let Some(obj) = ts.as_object()
            && let (Some(st), Some(en)) = (obj.get("start").and_then(|v| v.as_f64()), obj.get("end").and_then(|v| v.as_f64()))
        {
            rs.time_span = TimeSpan::Custom { start: st, end: en };
        }
    }
    if let Some(fps) = get_f64(p, "fps") {
        rs.frame_rate_override = Some(FrameRate::from_f64(fps));
    }
    if let Some(mb) = get_bool(p, "motionBlur") {
        rs.motion_blur = Some(mb);
    }
    if let Some(skip) = get_bool(p, "skipExistingFiles") {
        rs.skip_existing_files = skip;
    }
    if let Some(up) = get_bool(p, "useProxies") {
        rs.use_proxies = up;
    }
    Ok(json!({ "id": id, "renderSettings": rs }))
}

fn cmd_rq_set_output_module(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.setOutputModule requires 'id'")?;
    let mod_idx = get_usize(p, "moduleIndex").unwrap_or(0);
    let idx = find_rq_index(session, id)?;
    let om = session.project.render_queue[idx]
        .output_modules
        .get_mut(mod_idx)
        .ok_or("Output module index out of range")?;
    if let Some(tpl) = get_str(p, "template") {
        let prev_path = om.output_path.clone();
        let tl = tpl.to_ascii_lowercase();
        if tl.contains("exr") {
            *om = OutputModule::linear_exr_sequence();
        } else if tl.contains("png") || tl.contains("lossless") {
            *om = OutputModule::lossless_png_sequence();
        } else {
            *om = OutputModule::h264_default();
        }
        om.output_path = prev_path;
    }
    if let Some(fmt_s) = get_str(p, "format") {
        om.format = OutputFormat::from_name(fmt_s).ok_or_else(|| format!("Unknown format '{fmt_s}'"))?;
    }
    if let Some(ch) = get_str(p, "channels") {
        om.channels = match ch.to_ascii_lowercase().as_str() {
            "alpha" => OutputChannels::Alpha,
            "rgba" | "rgbalpha" | "rgb+alpha" => OutputChannels::RgbAlpha,
            _ => OutputChannels::Rgb,
        };
    }
    if let Some(bd) = get_u64(p, "bitDepth") {
        om.bit_depth = bd as u8;
    }
    if let Some(q) = get_u64(p, "quality") {
        om.quality = (q as u8).clamp(1, 100);
    }
    if let Some(pre) = get_bool(p, "premultiplied") {
        om.premultiplied = pre;
    }
    if let Some(aud) = get_bool(p, "includeAudio") {
        om.include_audio = aud;
    }
    if let Some(cs) = get_str(p, "colorSpace") {
        om.color_space = Some(ColorSpace::from_name(cs).ok_or_else(|| format!("Unknown color space '{cs}'"))?);
    }
    if let Some(pra) = get_str(p, "postRenderAction") {
        om.post_render_action = match pra.to_ascii_lowercase().as_str() {
            "import" => PostRenderAction::Import,
            "importandreplaceusage" | "replace" => PostRenderAction::ImportAndReplaceUsage,
            "setproxy" | "proxy" => PostRenderAction::SetProxy,
            _ => PostRenderAction::None,
        };
    }
    Ok(json!({ "id": id, "moduleIndex": mod_idx, "outputModule": om }))
}

fn cmd_rq_add_output_module(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.addOutputModule requires 'id'")?;
    let idx = find_rq_index(session, id)?;
    let comp_id = session.project.render_queue[idx].comp_id;
    let comp_name = session.project.comp_by_id(comp_id).map(|c| c.name.clone()).unwrap_or_else(|| "Comp".to_string());
    let fmt = match get_str(p, "format") {
        Some(f) => OutputFormat::from_name(f).ok_or_else(|| format!("Unknown format '{f}'"))?,
        None => OutputFormat::PngSequence,
    };
    let out_path = if let Some(explicit) = get_str(p, "path") {
        session.io.check_write(explicit)?
    } else {
        default_output_for(session, &comp_name, fmt, None)
    };
    let mut om = OutputModule::h264_default();
    om.format = fmt;
    om.output_path = out_path.clone();
    session.project.render_queue[idx].output_modules.push(om);
    let count = session.project.render_queue[idx].output_modules.len();
    Ok(json!({ "id": id, "moduleCount": count, "outputPath": out_path.display().to_string() }))
}

fn cmd_rq_remove_output_module(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let id = get_u64(p, "id").ok_or("renderQueue.removeOutputModule requires 'id'")?;
    let mod_idx = get_usize(p, "moduleIndex").ok_or("renderQueue.removeOutputModule requires 'moduleIndex'")?;
    let idx = find_rq_index(session, id)?;
    let item = &mut session.project.render_queue[idx];
    if item.output_modules.len() <= 1 {
        return Err("Cannot remove the last Output Module from a Render Queue item".to_string());
    }
    if mod_idx >= item.output_modules.len() {
        return Err("Output module index out of range".to_string());
    }
    item.output_modules.remove(mod_idx);
    Ok(json!({ "id": id, "moduleCount": item.output_modules.len() }))
}

fn cmd_rq_render(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let allow_missing = get_bool(p, "allowMissing").unwrap_or(true);
    session.reset_render_cancel();
    let opts = RenderQueueOptions {
        io_policy: session.io.clone(),
        allow_missing,
        cancel: session.render_cancel.clone(),
        base_dir: None,
    };

    // Snapshot project for immutable frame rendering inside the callback
    let render_proj = session.project.clone();
    let started = Instant::now();
    let mut latest_progress = RenderProgressSnapshot {
        active: true,
        ..Default::default()
    };

    let summary = run_render_queue(
        &mut session.project,
        &opts,
        |comp_id, time| {
            let ropts = RenderOptions::default();
            let effect_runner = |eid: &str,
                                 params: &std::collections::HashMap<String, crate::model::PropValue>,
                                 input: &crate::model::ImageF32,
                                 ctx: &crate::effects::EffectContext<'_>|
             -> crate::model::ImageF32 { crate::effects::apply_effect(eid, params, input, ctx) };
            let expr_eval = |proj: &crate::model::Project,
                             comp: &crate::model::Comp,
                             layer: &crate::model::Layer,
                             prop: &crate::model::Property,
                             t: f64|
             -> Option<crate::model::PropValue> {
                let code = prop.expression.as_deref()?;
                evaluate_expression(code, proj, comp, layer, prop, t).ok()
            };
            crate::compositor::render_comp_frame(
                &render_proj,
                comp_id,
                time,
                &ropts,
                &effect_runner,
                Some(&expr_eval),
            )
        },
        |prog| {
            let elapsed = started.elapsed().as_secs_f64().max(1e-6);
            let done = prog.frame_index + 1;
            let fps = done as f64 / elapsed;
            let rem = prog.total_frames.saturating_sub(done) as f64;
            latest_progress = RenderProgressSnapshot {
                active: true,
                item_id: Some(prog.item_id),
                comp_name: prog.comp_name.clone(),
                frame_index: prog.frame_index,
                total_frames: prog.total_frames,
                percent: (prog.fraction as f64) * 100.0,
                fps,
                eta_seconds: if fps > 0.0 { rem / fps } else { 0.0 },
                last_item: None,
            };
        },
    );

    latest_progress.active = false;
    let written: Vec<String> = summary.written_files.iter().map(|p| p.display().to_string()).collect();
    let failed: Vec<Value> = summary
        .failed_items
        .iter()
        .map(|(id, err)| json!({ "id": id, "error": err }))
        .collect();
    let result_json = json!({
        "completedItems": summary.completed_items,
        "failedItems": failed,
        "stoppedItems": summary.stopped_items,
        "writtenFiles": written,
        "skippedFrames": summary.skipped_frames,
        "warnings": summary.warnings,
        "elapsedMs": started.elapsed().as_secs_f64() * 1000.0,
    });
    latest_progress.last_item = Some(result_json.clone());
    session.render_progress = latest_progress;
    let job_id = session.next_job_id;
    session.next_job_id += 1;
    session.jobs.push(crate::session::BackgroundJob {
        id: job_id,
        kind: "renderQueue".to_string(),
        status: if summary.failed_items.is_empty() { "done".to_string() } else { "failed".to_string() },
        progress: 1.0,
        message: format!(
            "{} completed, {} failed, {} written",
            summary.completed_items.len(),
            summary.failed_items.len(),
            summary.written_files.len()
        ),
    });
    Ok(result_json)
}

fn cmd_rq_check_conflicts(session: &StudioSession) -> Result<Value, String> {
    let conflicts = check_queue_conflicts(&session.project, None);
    let list: Vec<Value> = conflicts.into_iter().map(|(id, reason)| json!({ "id": id, "reason": reason })).collect();
    Ok(json!({ "hasConflicts": !list.is_empty(), "conflicts": list }))
}

fn cmd_rq_export_formats() -> Result<Value, String> {
    let list: Vec<Value> = OutputFormat::ALL
        .iter()
        .map(|f| {
            json!({
                "name": f.name(),
                "extension": f.extension(),
                "sequence": f.is_sequence(),
                "audioOnly": f.is_audio_only(),
                "supportsAlpha": f.supports_alpha(),
            })
        })
        .collect();
    Ok(json!({ "count": list.len(), "formats": list }))
}

fn cmd_rq_auto_name(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let comp_name = session.project.comp_by_id(comp_id).ok_or("Composition not found")?.name.clone();
    let fmt = match get_str(p, "format") {
        Some(f) => OutputFormat::from_name(f).ok_or_else(|| format!("Unknown format '{f}'"))?,
        None => OutputFormat::H264Mp4,
    };
    let dir = get_str(p, "dir").map(Path::new);
    let path = default_output_for(session, &comp_name, fmt, dir);
    Ok(json!({ "path": path.display().to_string(), "format": fmt.name() }))
}

// ---------------------------------------------------------------------------
// Direct Render & Export
// ---------------------------------------------------------------------------

pub(crate) fn encode_frame_by_ext(
    frame: &crate::model::RenderFrame,
    ext: &str,
    quality: u8,
) -> Result<Vec<u8>, String> {
    match ext.to_ascii_lowercase().as_str() {
        "png" | "" => encode_png(&frame.color),
        "jpg" | "jpeg" => encode_jpeg(&frame.color, quality),
        "exr" => write_exr_frame(frame, &ExrWriteOptions::default()),
        "tif" | "tiff" => encode_tiff(&frame.color),
        "tga" => encode_tga(&frame.color, true),
        "bmp" => encode_bmp(&frame.color),
        "hdr" => encode_radiance_hdr(&frame.color),
        other => Err(format!("Unsupported still format '.{other}' (expected png|jpg|exr|tif|tga|bmp|hdr)")),
    }
}

fn cmd_render_frame(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let max_side = get_u64(p, "maxSide").unwrap_or(0) as u32;
    let include_b64 = get_bool(p, "includeBase64").unwrap_or(false);
    let quality = get_u64(p, "quality").unwrap_or(92).clamp(1, 100) as u8;

    let started = Instant::now();
    let mut frame = session.render_frame_at(comp_id, time, &RenderOptions::default())?;
    let render_ms = started.elapsed().as_secs_f64() * 1000.0;
    session.last_render_ms = render_ms;

    if max_side > 0 {
        frame.color = scale_image_max_side(&frame.color, max_side);
    }

    let ext = get_str(p, "format")
        .map(String::from)
        .or_else(|| {
            get_str(p, "path")
                .and_then(|s| Path::new(s).extension().and_then(|e| e.to_str()))
                .map(String::from)
        })
        .unwrap_or_else(|| "png".to_string());

    let bytes = encode_frame_by_ext(&frame, &ext, quality)?;
    let written = if let Some(path_str) = get_str(p, "path") {
        Some(session.io.write_bytes(path_str, &bytes)?.display().to_string())
    } else {
        None
    };

    let mut resp = json!({
        "compId": comp_id,
        "time": time,
        "width": frame.color.width,
        "height": frame.color.height,
        "format": ext,
        "bytes": bytes.len(),
        "renderMs": render_ms,
        "path": written,
    });
    if include_b64 {
        resp["base64"] = json!(crate::mcp::base64_encode(&bytes));
    }
    Ok(resp)
}

fn cmd_render_contact_sheet(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let times: Vec<f64> = if let Some(arr) = p.get("times").and_then(|v| v.as_array()) {
        let mut out = Vec::with_capacity(arr.len());
        for v in arr {
            out.push(v.as_f64().ok_or("All entries in 'times' must be numbers")?);
        }
        out
    } else {
        let count = get_usize(p, "count").unwrap_or(6).clamp(1, 36);
        let start = get_f64(p, "start").unwrap_or(0.0);
        let end = get_f64(p, "end").unwrap_or(comp.duration);
        (0..count)
            .map(|i| {
                if count == 1 {
                    start
                } else {
                    start + (end - start) * (i as f64 / (count - 1) as f64)
                }
            })
            .collect()
    };

    if times.is_empty() {
        return Err("Contact sheet requires at least one time sample".to_string());
    }

    let mut frames = Vec::with_capacity(times.len());
    let mut labels = Vec::with_capacity(times.len());
    for &t in &times {
        let f = session.render_frame_at(comp_id, t, &RenderOptions::default())?;
        frames.push(f.color);
        labels.push(format!("{t:.2}s"));
    }

    let cols = get_u64(p, "columns").map(|c| c as u32);
    let max_side = get_u64(p, "maxSide").unwrap_or(1280) as u32;
    let (sheet, c, r, cw, ch) = build_contact_sheet(&frames, cols, Some(&labels), max_side)?;
    let png = encode_png(&sheet)?;
    let written = if let Some(path_str) = get_str(p, "path") {
        Some(session.io.write_bytes(path_str, &png)?.display().to_string())
    } else {
        None
    };

    let mut resp = json!({
        "compId": comp_id,
        "times": times,
        "columns": c,
        "rows": r,
        "cellWidth": cw,
        "cellHeight": ch,
        "width": sheet.width,
        "height": sheet.height,
        "bytes": png.len(),
        "path": written,
    });
    if get_bool(p, "includeBase64").unwrap_or(false) {
        resp["base64"] = json!(crate::mcp::base64_encode(&png));
    }
    Ok(resp)
}

fn cmd_render_save_still(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    if get_str(p, "path").is_none() {
        return Err("render.saveStill requires 'path'".to_string());
    }
    cmd_render_frame(session, p)
}

fn cmd_render_export_lottie(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let report = export_comp_to_lottie(comp, Some(&session.project));
    if let Some(path_str) = get_str(p, "path") {
        let written = session.io.write_string(path_str, &report.json)?;
        return Ok(json!({
            "path": written.display().to_string(),
            "bytes": report.json.len(),
            "warnings": report.warnings,
        }));
    }
    Ok(json!({ "json": report.json, "warnings": report.warnings }))
}

fn cmd_render_export_dotlottie(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let path_str = get_str(p, "path").ok_or("render.exportDotLottie requires 'path'")?;
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let (bytes, warnings) = export_comp_to_dotlottie(comp, Some(&session.project))?;
    let written = session.io.write_bytes(path_str, &bytes)?;
    Ok(json!({
        "path": written.display().to_string(),
        "bytes": bytes.len(),
        "warnings": warnings,
    }))
}

fn cmd_render_export_aep(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let path_str = get_str(p, "path").ok_or("render.exportAep requires 'path'")?;
    let rep = export_aep(&session.project);
    let written = session.io.write_bytes(path_str, &rep.bytes)?;
    Ok(json!({
        "path": written.display().to_string(),
        "bytes": rep.bytes.len(),
        "convertedItems": rep.converted_items,
        "convertedLayers": rep.converted_layers,
        "convertedEffects": rep.converted_effects,
        "unmappedEffects": rep.unmapped_effects,
        "warnings": rep.warnings,
    }))
}

// ---------------------------------------------------------------------------
// ExtendScript & ScriptUI
// ---------------------------------------------------------------------------

fn cmd_script_run(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    if session.io.is_confined() {
        return Err("ExtendScript execution is disabled when I/O is confined".to_string());
    }
    let code = get_str(p, "code").ok_or("script.run requires 'code'")?;
    let res = run_script(code, &mut session.project, &session.io, None)?;
    for line in &res.output {
        session.log(format!("[JSX] {line}"));
    }
    session.script_windows.extend(res.windows.clone());
    Ok(json!({
        "returnValue": res.return_value,
        "output": res.output,
        "undoGroups": res.undo_groups,
        "windowsCreated": res.windows.len(),
        "includedFiles": res.included_files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
    }))
}

fn cmd_script_run_file(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    if session.io.is_confined() {
        return Err("ExtendScript execution is disabled when I/O is confined".to_string());
    }
    let path_str = get_str(p, "path").ok_or("script.runFile requires 'path'")?;
    let resolved = session.io.check_read(path_str)?;
    let code = session.io.read_to_string(&resolved)?;
    let base_dir = resolved.parent();
    let res = run_script(&code, &mut session.project, &session.io, base_dir)?;
    for line in &res.output {
        session.log(format!("[JSX] {line}"));
    }
    session.script_windows.extend(res.windows.clone());
    Ok(json!({
        "path": resolved.display().to_string(),
        "returnValue": res.return_value,
        "output": res.output,
        "undoGroups": res.undo_groups,
        "windowsCreated": res.windows.len(),
    }))
}

fn cmd_script_eval_expression(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    let code = get_str(p, "code").ok_or("script.evalExpression requires 'code'")?;
    let comp_id = session.resolve_comp_id(p.get("comp"))?;
    let layer_uid = session.resolve_layer_uid(comp_id, p.get("layer"))?;
    let path = get_str(p, "path").unwrap_or("Transform.Opacity");
    let time = get_f64(p, "time").unwrap_or(session.current_time);
    let comp = session.project.comp_by_id(comp_id).ok_or("Composition not found")?;
    let layer = comp.layer_by_id(layer_uid).ok_or("Layer not found")?;
    let prop = layer.property_by_path(path).ok_or_else(|| format!("Property '{path}' not found"))?;
    let val = evaluate_expression(code, &session.project, comp, layer, prop, time).map_err(|e| e.to_string())?;
    Ok(json!({ "value": prop_value_to_json(&val), "time": time }))
}

fn cmd_scriptui_get_window(session: &StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    if let Some(i) = get_usize(p, "index") {
        let w = session.script_windows.get(i).ok_or("ScriptUI window index out of range")?;
        return Ok(serde_json::to_value(w).unwrap_or(Value::Null));
    }
    if let Some(title) = get_str(p, "title") {
        let w = session
            .script_windows
            .iter()
            .find(|w| w.title.eq_ignore_ascii_case(title))
            .ok_or_else(|| format!("ScriptUI window '{title}' not found"))?;
        return Ok(serde_json::to_value(w).unwrap_or(Value::Null));
    }
    Err("scriptui.getWindow requires 'index' or 'title'".to_string())
}

fn cmd_scriptui_close_window(session: &mut StudioSession, p: &Map<String, Value>) -> Result<Value, String> {
    if let Some(i) = get_usize(p, "index") {
        if i >= session.script_windows.len() {
            return Err("ScriptUI window index out of range".to_string());
        }
        let w = session.script_windows.remove(i);
        return Ok(json!({ "closed": w.title, "remaining": session.script_windows.len() }));
    }
    if let Some(title) = get_str(p, "title") {
        let idx = session
            .script_windows
            .iter()
            .position(|w| w.title.eq_ignore_ascii_case(title))
            .ok_or_else(|| format!("ScriptUI window '{title}' not found"))?;
        let w = session.script_windows.remove(idx);
        return Ok(json!({ "closed": w.title, "remaining": session.script_windows.len() }));
    }
    Err("scriptui.closeWindow requires 'index' or 'title'".to_string())
}
