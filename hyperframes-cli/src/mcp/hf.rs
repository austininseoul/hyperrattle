//! The `hf_*` tools: edit, check and render the open HTML project.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hyperframes_bridge::{ExportFormat, HfElementKind, HtmlPatchOp};
use hyperframes_server::guard::{parse_ops, write_output};
use hyperframes_server::render::{self, NO_ELEMENTS, RenderRequest, render_options};
use hyperframes_server::store::bridge_can_patch;
use hyperframes_server::{Change, HfError, ProjectStore, inspect, lint};
use rattlefx_engine::export::encode_png;
use rattlefx_engine::mcp::base64_encode;
use rattlefx_engine::session::scale_image_max_side;
use serde_json::{Map, Value, json};

use super::{Rpc, Server, invalid, no_project, tool_error, tool_ok};
use crate::blocks::{self, Placement};

/// Large enough to read titles, small enough for a model's context.
const DEFAULT_MAX_SIDE: u64 = 960;

type Args = Map<String, Value>;

impl Server {
    pub(super) fn call_hf(&mut self, name: &str, args: &Args) -> Rpc {
        let result = match name {
            "hf_open_html" => {
                if args.contains_key("path") == args.contains_key("html") {
                    return Err(invalid("hf_open_html requires either 'path' or 'html'"));
                }
                self.hf_open(args)
            }
            "hf_get_html" => self.project().map(|s| {
                json!({ "html": s.html(), "path": s.path().map(|p| p.display().to_string()), "revision": s.revision() })
            }),
            "hf_patch_html" => {
                let ops = parse_ops(args["ops"].clone()).map_err(|e| invalid(&e.message))?;
                self.project().map(|_| ()).and_then(|()| self.apply(&ops)).map(|c| json!(c))
            }
            "hf_lint" => self.project().map(|s| json!(lint::lint(s.html(), s.base_dir()))),
            "hf_timeline" => self.project().map(|s| inspect::timeline_json(s.doc())),
            "hf_snapshot" => {
                if ["time", "times", "count"].iter().filter(|k| args.contains_key(**k)).count() > 1 {
                    return Err(invalid("hf_snapshot takes only one of 'time', 'times' and 'count'"));
                }
                return Ok(self.hf_snapshot(args).unwrap_or_else(|e| tool_error(&e)));
            }
            "hf_render_video" => self.hf_render(args),
            "hf_add_block" => self.hf_add_block(args),
            "hf_undo" => self.step(true),
            "hf_redo" => self.step(false),
            _ => return Err(invalid(&format!("Unknown tool '{name}'"))),
        };
        Ok(match result {
            Ok(body) => tool_ok(&body),
            Err(e) => tool_error(&e),
        })
    }

    fn hf_open(&mut self, args: &Args) -> Result<Value, HfError> {
        match str_arg(args, "path") {
            Some(path) => self.open_path(Path::new(path))?,
            None => self.open_html(str_arg(args, "html").unwrap_or_default().to_string())?,
        }
        let store = self.store.as_ref().ok_or_else(no_project)?;
        let report = lint::lint(store.html(), store.base_dir());
        Ok(json!({
            "revision": store.revision(),
            "info": inspect::info_json(store.doc(), store.path()),
            "errorCount": report.error_count,
            "warningCount": report.warning_count,
        }))
    }

    fn apply(&mut self, ops: &[HtmlPatchOp]) -> Result<Change, HfError> {
        let change = self.store.as_mut().ok_or_else(no_project)?.patch(ops)?;
        Ok(self.notify(change))
    }

    fn hf_add_block(&mut self, args: &Args) -> Result<Value, HfError> {
        let block = str_arg(args, "block").unwrap_or_default();
        let at = Placement {
            start: num_arg(args, "start").unwrap_or(0.0),
            duration: num_arg(args, "duration"),
            track: args.get("track").and_then(Value::as_i64).and_then(|t| i32::try_from(t).ok()),
            text: str_arg(args, "text").map(String::from),
        };
        let plan = blocks::plan(block, self.project()?.doc(), &at)?;
        let change = self.apply(&plan.ops)?;
        Ok(json!({
            "block": block,
            "elementIds": plan.element_ids,
            "start": plan.start,
            "duration": plan.duration,
            "trackIndex": plan.track_index,
            "changed": change.changed,
            "htmlChanged": change.html_changed,
            "revision": change.revision,
            "warnings": change.warnings,
        }))
    }

    fn hf_snapshot(&mut self, args: &Args) -> Result<Value, HfError> {
        self.project()?;
        self.check_output(args)?;
        let output = str_arg(args, "output_path");
        if output.is_some_and(|p| Path::new(p).extension().is_none_or(|e| !e.eq_ignore_ascii_case("png"))) {
            return Err(HfError::new("invalid-output", "hf_snapshot writes PNG; output_path must end in .png")
                .with_hint("Use hf_render_video with a time for JPEG or EXR stills"));
        }
        let store = self.store.as_ref().ok_or_else(no_project)?;
        let doc = store.doc();
        let max_side = args.get("max_side").and_then(Value::as_u64).unwrap_or(DEFAULT_MAX_SIDE) as u32;
        // Rendering at the delivered size is faster than scaling a full-size frame down.
        let fit = f64::from(max_side) / f64::from(doc.width.max(doc.height).max(1));
        let options = render_options(num_arg(args, "scale").unwrap_or(fit.min(1.0)), "full", "auto")?;

        let times = if let Some(count) = args.get("count").and_then(Value::as_u64) {
            render::spread_times(count as usize, doc.duration)
        } else if let Some(times) = args.get("times").and_then(Value::as_array) {
            times.iter().filter_map(Value::as_f64).collect()
        } else {
            vec![num_arg(args, "time").unwrap_or(0.0)]
        };
        let started = std::time::Instant::now();
        let images = render::render_frames(store.project(), &times, &options, Some(&*self.cancel))?;
        let render_ms = started.elapsed().as_secs_f64() * 1000.0;
        let (png, width, height) = match images.as_slice() {
            [frame] => {
                let frame = scale_image_max_side(frame, max_side);
                let png = encode_png(&frame).map_err(|e| HfError::new("encode-error", e))?;
                (png, frame.width, frame.height)
            }
            _ => render::contact_sheet(&images, &times, max_side)?,
        };
        let warnings: &[&str] = if bridge_can_patch() { &[] } else { &[NO_ELEMENTS] };
        let written = output.map(|p| self.write(p, &png)).transpose()?;
        let meta = json!({
            "times": times,
            "width": width,
            "height": height,
            "bytes": png.len(),
            "renderMs": render_ms,
            "outputPath": written.map(|p| p.display().to_string()),
            "warnings": warnings,
        });
        Ok(json!({
            "content": [
                { "type": "image", "data": base64_encode(&png), "mimeType": "image/png" },
                { "type": "text", "text": meta.to_string() },
            ],
            "isError": false,
        }))
    }

    fn hf_render(&mut self, args: &Args) -> Result<Value, HfError> {
        self.project()?;
        self.check_output(args)?;
        let output = str_arg(args, "output_path").unwrap_or_default();
        let (format, lottie_json) = render_format(str_arg(args, "format"), output)?;
        let unread = !bridge_can_patch();
        if unread && matches!(format, ExportFormat::Lottie | ExportFormat::Ecproj) {
            return Err(HfError::new("bridge-unavailable", "This build's HTML bridge does not read HTML elements")
                .with_hint("Use a build with the full hyperframes-bridge; `hyperframes doctor` reports its status"));
        }
        let request = RenderRequest {
            lottie_json,
            cancel: Some(Arc::clone(&self.cancel)),
            time: num_arg(args, "time"),
            start: num_arg(args, "start"),
            end: num_arg(args, "end"),
            fps: num_arg(args, "fps"),
            options: render_options(
                num_arg(args, "scale").unwrap_or(1.0),
                str_arg(args, "quality").unwrap_or("full"),
                str_arg(args, "backend").unwrap_or("auto"),
            )?,
            ..RenderRequest::new(format)
        };
        let store = self.store.as_ref().ok_or_else(no_project)?;
        // The compiled project, not the HTML: it also holds engine edits that HTML cannot express.
        let mut out = render::render_project(store.project(), &request)?;
        if format == ExportFormat::Html {
            out.bytes = store.html().as_bytes().to_vec();
        } else if unread {
            out.warnings.push(NO_ELEMENTS.to_string());
        }
        if render::is_video(format) && has_audio(store) {
            out.warnings.push("Audio elements are not mixed into the export; the file has no sound".to_string());
        }
        let written = self.write(output, &out.bytes)?;
        Ok(json!({
            "output": written.display().to_string(),
            "format": render::format_name(format),
            "width": out.width,
            "height": out.height,
            "frames": out.frames,
            "fps": out.fps,
            "bytes": out.bytes.len(),
            "timings": out.timings,
            "warnings": out.warnings,
        }))
    }

    fn write(&self, output: &str, bytes: &[u8]) -> Result<PathBuf, HfError> {
        // Encoding cannot be interrupted, so the cancellation may have come after the last frame.
        if self.is_cancelled() {
            return Err(HfError::new("cancelled", "The request was cancelled"));
        }
        write_output(&self.io, Path::new(output), bytes)
    }
}

/// The format of a render, and whether Lottie goes into plain JSON. As in the CLI, the format and
/// the file extension must agree.
fn render_format(name: Option<&str>, output: &str) -> Result<(ExportFormat, bool), HfError> {
    let ext = Path::new(output).extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let wanted = name.unwrap_or(&ext);
    let format = ExportFormat::parse(wanted).ok_or_else(|| {
        HfError::new("invalid-format", format!("Unknown format '{wanted}'")).with_hint(
            "Give output_path an extension such as .mp4, .webm, .mov or .gif, or set format; \
             a .json file needs the format lottie",
        )
    })?;
    let usual = render::extension(format);
    if !ext.is_empty() && !render::extension_fits(format, &ext) {
        let message = format!("The format {} does not go into a .{ext} file", render::format_name(format));
        return Err(HfError::new("format-mismatch", message)
            .with_hint(format!("Name output_path *.{usual}, or change format")));
    }
    Ok((format, ext == "json"))
}

fn has_audio(store: &ProjectStore) -> bool {
    store.doc().elements.iter().any(|e| e.kind == HfElementKind::Audio)
}

fn str_arg<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.get(key)?.as_str()
}

fn num_arg(args: &Args, key: &str) -> Option<f64> {
    args.get(key)?.as_f64()
}

fn tool(name: &str, description: &str, required: &[&str], properties: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "required": required,
            "properties": properties,
        },
    })
}

pub(super) fn tools() -> Value {
    let scale = json!({ "type": "number", "description": "Resolution scale above 0, at most 1" });
    json!([
        tool(
            "hf_open_html",
            "Open a HyperFrames project; call this first. Pass 'path' (project directory or .html file; edits are \
             saved to it) or 'html' (in-memory document, not saved). Replaces the open project and its undo history.",
            &[],
            json!({
                "path": { "type": "string", "description": "Project directory or .html file inside the read roots" },
                "html": { "type": "string", "description": "A complete HTML document" },
            }),
        ),
        tool(
            "hf_get_html",
            "Read the current HTML source. Use it before patching, to learn element ids and structure.",
            &[],
            json!({}),
        ),
        tool(
            "hf_patch_html",
            "Edit the HTML with a list of operations, applied in order as one undo step; if one fails, none is \
             applied. Prefer this over command_run for text, timing, style, effects and keyframes. Operations \
             (? = optional): set_timing{element_id,start?,duration?,track_index?}, \
             set_transform{element_id,x?,y?,width?,height?,rotation?,scale_x?,scale_y?,opacity?}, \
             set_text{element_id,text}, set_style{element_id,property,value}, \
             add_effect{element_id,effect:{effect_id,params?}}, \
             update_effect_param{element_id,effect_index,param,value}, remove_effect{element_id,effect_index}, \
             set_blend_mode{element_id,blend_mode}, add_keyframe{element_id,keyframe:{property,time,value,easing?}}, \
             remove_keyframe{element_id,property,time}, set_expression{element_id,property,expression}, \
             add_element{html_snippet}, delete_element{element_id}, set_variable{name,value}, \
             set_composition_meta{width?,height?,fps?,duration?}. Find effect ids with list_effects.",
            &["ops"],
            json!({
                "ops": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "required": ["op"],
                        "properties": { "op": { "type": "string" } },
                    },
                    "description": "Example: [{\"op\":\"set_text\",\"element_id\":\"title\",\"text\":\"Hi\"}]",
                },
            }),
        ),
        tool(
            "hf_lint",
            "Check the open project for errors, unsafe text placement and low contrast. Use it after edits and \
             before rendering; each finding has a line, a column and a fix hint.",
            &[],
            json!({}),
        ),
        tool(
            "hf_timeline",
            "List the tracks with their clips, start times, durations, effects, keyframes and expressions. Use it \
             to see what is on screen when.",
            &[],
            json!({}),
        ),
        tool(
            "hf_snapshot",
            "See the composition: returns a PNG of one time, or a labelled contact sheet for several. Use it to \
             verify edits before a video render. Give one of 'time', 'times' and 'count' (evenly spread); the \
             default is time 0.",
            &[],
            json!({
                "time": { "type": "number", "minimum": 0, "description": "Seconds" },
                "times": {
                    "type": "array", "minItems": 1, "maxItems": 36,
                    "items": { "type": "number", "minimum": 0 },
                    "description": "Seconds",
                },
                "count": { "type": "integer", "minimum": 1, "maximum": 36 },
                "scale": scale,
                "max_side": {
                    "type": "integer", "minimum": 16, "maximum": 4096,
                    "description": "Longest side of the returned image in pixels (default 960)",
                },
                "output_path": { "type": "string", "description": "Also save the image to this .png file" },
            }),
        ),
        tool(
            "hf_render_video",
            "Render the project to a file and return its path, size and timings, not its bytes. Use it for the \
             final export; hf_snapshot is faster for checking. The format follows the extension of output_path \
             unless 'format' is set. Long renders need memory: limit them with start/end or scale.",
            &["output_path"],
            json!({
                "output_path": { "type": "string", "description": "File inside the write roots, such as out.mp4" },
                "format": {
                    "type": "string",
                    "description": "h264, hevc, av1, prores, webm, gif, png, jpeg, exr, lottie (.lottie or .json), \
                        ecproj or html; must agree with the extension of output_path",
                },
                "start": { "type": "number", "minimum": 0, "description": "Video formats: start in seconds" },
                "end": { "type": "number", "minimum": 0, "description": "Video formats: end in seconds" },
                "time": { "type": "number", "minimum": 0, "description": "Still formats: time in seconds" },
                "fps": { "type": "number", "description": "Default: the composition's frame rate" },
                "scale": scale,
                "quality": { "type": "string", "enum": ["full", "draft"] },
                "backend": { "type": "string", "enum": ["auto", "gpu", "cpu"] },
            }),
        ),
        tool(
            "hf_add_block",
            "Insert a ready-made animated block, which is quicker than writing elements by hand. Returns the new \
             element ids for further patches.",
            &["block"],
            json!({
                "block": {
                    "type": "string",
                    "enum": [
                        "kinetic-title", "glass-lower-third", "animated-captions", "card-stage-3d",
                        "hdr-glow-title", "particle-burst", "animated-bar-chart", "flash-through-white",
                        "film-grain-vignette", "lottie-badge",
                    ],
                },
                "start": { "type": "number", "minimum": 0, "description": "Seconds (default 0)" },
                "duration": { "type": "number", "minimum": 0, "description": "Seconds" },
                "track": { "type": "integer", "minimum": -1000, "maximum": 1000 },
                "text": { "type": "string" },
            }),
        ),
        tool(
            "hf_undo",
            "Undo the last change to the project, whether from hf_patch_html, hf_add_block, command_run or an \
             edit of the file on disk.",
            &[],
            json!({}),
        ),
        tool("hf_redo", "Redo the change that hf_undo reverted last.", &[], json!({})),
    ])
}
