//! Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio for RattleFX.
//!
//! Features:
//! - Full JSON-RPC 2.0 lifecycle (`initialize`, `notifications/initialized`, `ping`,
//!   `tools/list`, `tools/call`, `resources/list`, `resources/read`).
//! - 12 tools: `command_list`, `command_run`, `command_batch`, `batch`, `list_commands`,
//!   `execute_command`, `doc_inspect`, `render_preview` (single frame + multi-time contact sheets),
//!   `render_frame`, `list_effects`, `agent_folders`, `run_script`.
//! - 4 resources: `rattlefx://document`, `rattlefx://commands`, `effectcraft://document`,
//!   `effectcraft://commands`.
//! - Strict `-32602` validation rejecting unknown parameter/argument keys.
//! - `-32700` parse-error recovery so malformed JSON lines never kill the server.
//! - Full [`crate::io_policy::IoPolicy`] confinement enforcement.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::commands::command_catalog_slice;
use crate::compositor::RenderOptions;
use crate::effects::effect_catalog;
use crate::export::encode_png;
use crate::script::run_script;
use crate::session::{StudioSession, build_contact_sheet, scale_image_max_side};

pub const PROTOCOL_VERSION: &str = "2024-11-05";

pub const ERR_PARSE: i64 = -32700;
pub const ERR_INVALID_REQUEST: i64 = -32600;
pub const ERR_METHOD_NOT_FOUND: i64 = -32601;
pub const ERR_INVALID_PARAMS: i64 = -32602;
pub const ERR_INTERNAL: i64 = -32603;

/// Stateful MCP JSON-RPC 2.0 server wrapping a [`StudioSession`].
pub struct McpServer {
    pub session: StudioSession,
    pub initialized: bool,
}

impl McpServer {
    pub fn new(session: StudioSession) -> Self {
        Self {
            session,
            initialized: false,
        }
    }

    /// Runs the MCP server reading newline-delimited JSON-RPC messages from stdin
    /// and writing responses to stdout until EOF.
    pub fn run_stdio(&mut self) -> io::Result<()> {
        let stdin = io::stdin();
        let stdout = io::stdout();
        self.run_io(stdin.lock(), stdout.lock())
    }

    /// Runs the MCP JSON-RPC loop over arbitrary `BufRead` / `Write` streams (used by stdio & tests).
    pub fn run_io<R: BufRead, W: Write>(&mut self, mut reader: R, mut writer: W) -> io::Result<()> {
        const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
        loop {
            let mut raw = Vec::new();
            let mut oversized = false;
            let mut eof = false;
            loop {
                let buf = reader.fill_buf()?;
                if buf.is_empty() {
                    eof = true;
                    break;
                }
                if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                    if !oversized {
                        if raw.len() + nl + 1 > MAX_LINE_BYTES {
                            oversized = true;
                            raw.clear();
                        } else {
                            raw.extend_from_slice(&buf[..=nl]);
                        }
                    }
                    reader.consume(nl + 1);
                    break;
                }
                let n = buf.len();
                if !oversized {
                    if raw.len() + n > MAX_LINE_BYTES {
                        oversized = true;
                        raw.clear();
                    } else {
                        raw.extend_from_slice(buf);
                    }
                }
                reader.consume(n);
            }
            if eof && raw.is_empty() && !oversized {
                break;
            }
            let resp = if oversized {
                Some(rpc_error(Value::Null, ERR_INVALID_REQUEST, "Request line exceeds 4 MiB limit").to_string())
            } else {
                let trimmed = raw.trim_ascii();
                if trimmed.is_empty() {
                    continue;
                }
                match std::str::from_utf8(trimmed) {
                    Ok(line) => self.handle_line(line),
                    Err(e) => Some(rpc_error(Value::Null, ERR_PARSE, &format!("Parse error: invalid UTF-8: {e}")).to_string()),
                }
            };
            if let Some(resp) = resp {
                writer.write_all(resp.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
            if eof {
                break;
            }
        }
        Ok(())
    }

    /// Parses and handles one newline-delimited JSON-RPC 2.0 line.
    ///
    /// Malformed JSON returns a `-32700` Parse Error response and leaves the server healthy.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let parsed: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                let err = rpc_error(Value::Null, ERR_PARSE, &format!("Parse error: {e}"));
                return Some(err.to_string());
            }
        };
        self.handle_request(parsed).map(|v| v.to_string())
    }

    /// Handles one parsed JSON-RPC 2.0 request or notification object.
    /// Returns `None` for notifications (no `id` field).
    pub fn handle_request(&mut self, req: Value) -> Option<Value> {
        let Some(obj) = req.as_object() else {
            return Some(rpc_error(Value::Null, ERR_INVALID_REQUEST, "JSON-RPC request must be an object"));
        };

        let id_opt = obj.get("id").cloned();
        let is_notification = id_opt.is_none();
        let id = id_opt.unwrap_or(Value::Null);

        if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
            return if is_notification {
                None
            } else {
                Some(rpc_error(id, ERR_INVALID_REQUEST, "Missing or invalid 'jsonrpc': expected \"2.0\""))
            };
        }

        let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
            return if is_notification {
                None
            } else {
                Some(rpc_error(id, ERR_INVALID_REQUEST, "Missing 'method' string"))
            };
        };

        let params = obj.get("params").cloned().unwrap_or(Value::Object(Map::new()));

        // Notifications produce no response and must never execute request methods such as tools/call.
        if method == "notifications/initialized" || method.starts_with("notifications/") {
            if method == "notifications/initialized" {
                self.initialized = true;
            }
            return None;
        }
        if is_notification {
            return None;
        }

        let result = match method {
            "initialize" => self.handle_initialize(params),
            "ping" => self.handle_ping(params),
            "tools/list" => self.handle_tools_list(params),
            "tools/call" => self.handle_tools_call(params),
            "resources/list" => self.handle_resources_list(params),
            "resources/read" => self.handle_resources_read(params),
            other => Err((ERR_METHOD_NOT_FOUND, format!("Unknown method '{other}'"))),
        };

        Some(match result {
            Ok(val) => rpc_ok(id, val),
            Err((code, msg)) => rpc_error(id, code, &msg),
        })
    }

    fn handle_initialize(&mut self, params: Value) -> Result<Value, (i64, String)> {
        let obj = expect_object(&params, "initialize params")?;
        reject_unknown_keys(obj, &["protocolVersion", "capabilities", "clientInfo"])?;
        self.initialized = true;
        Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {
                "tools": {},
                "resources": {},
            },
            "serverInfo": {
                "name": "rattlefx-mcp",
                "version": env!("CARGO_PKG_VERSION"),
            }
        }))
    }

    fn handle_ping(&self, params: Value) -> Result<Value, (i64, String)> {
        let obj = expect_object(&params, "ping params")?;
        reject_unknown_keys(obj, &[])?;
        Ok(json!({}))
    }

    fn handle_tools_list(&self, params: Value) -> Result<Value, (i64, String)> {
        let obj = expect_object(&params, "tools/list params")?;
        reject_unknown_keys(obj, &["cursor"])?;
        Ok(json!({ "tools": tool_definitions() }))
    }

    fn handle_resources_list(&self, params: Value) -> Result<Value, (i64, String)> {
        let obj = expect_object(&params, "resources/list params")?;
        reject_unknown_keys(obj, &["cursor"])?;
        Ok(json!({
            "resources": [
                {
                    "uri": "rattlefx://document",
                    "name": "RattleFX Document Summary",
                    "description": "Live JSON summary of the current RattleFX project, compositions, layers, and undo state.",
                    "mimeType": "application/json",
                },
                {
                    "uri": "rattlefx://commands",
                    "name": "RattleFX Command Catalog",
                    "description": "Complete catalog of 450+ undoable and query commands with schemas.",
                    "mimeType": "application/json",
                },
                {
                    "uri": "effectcraft://document",
                    "name": "EffectCraft Document Summary (Alias)",
                    "description": "EffectCraft-compatible alias for rattlefx://document.",
                    "mimeType": "application/json",
                },
                {
                    "uri": "effectcraft://commands",
                    "name": "EffectCraft Command Catalog (Alias)",
                    "description": "EffectCraft-compatible alias for rattlefx://commands.",
                    "mimeType": "application/json",
                },
            ]
        }))
    }

    fn handle_resources_read(&self, params: Value) -> Result<Value, (i64, String)> {
        let obj = expect_object(&params, "resources/read params")?;
        reject_unknown_keys(obj, &["uri"])?;
        let uri = obj
            .get("uri")
            .and_then(|v| v.as_str())
            .ok_or_else(|| (ERR_INVALID_PARAMS, "resources/read requires string 'uri'".to_string()))?;

        let text = match uri {
            "rattlefx://document" | "effectcraft://document" => {
                serde_json::to_string_pretty(&self.session.summary_json())
                    .map_err(|e| (ERR_INTERNAL, format!("Serialize document error: {e}")))?
            }
            "rattlefx://commands" | "effectcraft://commands" => {
                serde_json::to_string_pretty(command_catalog_slice())
                    .map_err(|e| (ERR_INTERNAL, format!("Serialize commands error: {e}")))?
            }
            other => {
                return Err((ERR_INVALID_PARAMS, format!("Unknown resource URI '{other}'")));
            }
        };

        Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "application/json",
                "text": text,
            }]
        }))
    }

    fn handle_tools_call(&mut self, params: Value) -> Result<Value, (i64, String)> {
        let obj = expect_object(&params, "tools/call params")?;
        reject_unknown_keys(obj, &["name", "arguments"])?;

        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| (ERR_INVALID_PARAMS, "tools/call requires string 'name'".to_string()))?;

        let args_val = obj.get("arguments").cloned().unwrap_or_else(|| Value::Object(Map::new()));
        let args = expect_object(&args_val, "tools/call arguments")?;

        match name {
            "command_list" | "list_commands" => self.tool_command_list(args),
            "command_run" | "execute_command" => self.tool_command_run(args),
            "command_batch" | "batch" => self.tool_command_batch(args),
            "doc_inspect" => self.tool_doc_inspect(args),
            "render_preview" => self.tool_render_preview(args),
            "render_frame" => self.tool_render_frame(args),
            "list_effects" => self.tool_list_effects(args),
            "agent_folders" => self.tool_agent_folders(args),
            "run_script" => self.tool_run_script(args),
            other => Err((ERR_INVALID_PARAMS, format!("Unknown tool '{other}'"))),
        }
    }

    fn tool_command_list(&self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["menu", "filter", "query", "limit"])?;
        let menu_filter = args.get("menu").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase());
        let query = args
            .get("filter")
            .or_else(|| args.get("query"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_ascii_lowercase());
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(1000) as usize;

        let mut list = Vec::new();
        for c in command_catalog_slice() {
            if let Some(ref m) = menu_filter
                && !c.menu.to_ascii_lowercase().contains(m)
            {
                continue;
            }
            if let Some(ref q) = query
                && !c.id.to_ascii_lowercase().contains(q)
                && !c.label.to_ascii_lowercase().contains(q)
                && !c.description.to_ascii_lowercase().contains(q)
            {
                continue;
            }
            list.push(json!({
                "id": c.id,
                "label": c.label,
                "menu": c.menu,
                "shortcut": c.shortcut,
                "description": c.description,
            }));
            if list.len() >= limit {
                break;
            }
        }
        Ok(tool_ok_json(json!({
            "total": command_catalog_slice().len(),
            "count": list.len(),
            "commands": list,
        })))
    }

    fn tool_command_run(&mut self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["command", "id", "params"])?;
        let cmd_id = args
            .get("command")
            .or_else(|| args.get("id"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| (ERR_INVALID_PARAMS, "command_run requires string 'command' (or 'id')".to_string()))?;
        let params = args.get("params").cloned().unwrap_or_else(|| Value::Object(Map::new()));
        if !params.is_object() && !params.is_null() {
            return Err((ERR_INVALID_PARAMS, "'params' must be a JSON object".to_string()));
        }
        match self.session.dispatch(cmd_id, params) {
            Ok(val) => Ok(tool_ok_json(val)),
            Err(err) => Ok(tool_err_text(err)),
        }
    }

    fn tool_command_batch(&mut self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["commands", "atomic", "stop_on_error", "stopOnError"])?;
        let cmds = args
            .get("commands")
            .and_then(|v| v.as_array())
            .ok_or_else(|| (ERR_INVALID_PARAMS, "command_batch requires 'commands' array".to_string()))?;
        let atomic = args.get("atomic").and_then(|v| v.as_bool()).unwrap_or(false);
        let stop_on_error = args
            .get("stop_on_error")
            .or_else(|| args.get("stopOnError"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        // Pre-validate every batch item's keys so bad schema fails cleanly with -32602
        let mut parsed_steps: Vec<(String, Value)> = Vec::with_capacity(cmds.len());
        for (i, item) in cmds.iter().enumerate() {
            let obj = item.as_object().ok_or_else(|| {
                (ERR_INVALID_PARAMS, format!("Batch item {i} must be an object"))
            })?;
            reject_unknown_keys(obj, &["command", "id", "params"])?;
            let cid = obj
                .get("command")
                .or_else(|| obj.get("id"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| (ERR_INVALID_PARAMS, format!("Batch item {i} missing 'command' string")))?;
            let p = obj.get("params").cloned().unwrap_or_else(|| Value::Object(Map::new()));
            parsed_steps.push((cid.to_string(), p));
        }

        let before_project = if atomic { Some(self.session.project.clone()) } else { None };
        let before_history = if atomic { Some(self.session.history.clone()) } else { None };
        if atomic {
            self.session.history.begin_undo_group("MCP Batch");
        }

        let mut results = Vec::with_capacity(parsed_steps.len());
        let mut had_error = false;
        for (i, (cid, p)) in parsed_steps.into_iter().enumerate() {
            match self.session.dispatch(&cid, p) {
                Ok(val) => results.push(json!({ "index": i, "command": cid, "ok": true, "result": val })),
                Err(err) => {
                    had_error = true;
                    results.push(json!({ "index": i, "command": cid, "ok": false, "error": err }));
                    if atomic || stop_on_error {
                        break;
                    }
                }
            }
        }

        if atomic {
            self.session.history.end_undo_group();
            if had_error {
                if let Some(proj) = before_project {
                    self.session.project = proj;
                }
                if let Some(hist) = before_history {
                    self.session.history = hist;
                }
            }
        }

        let payload = json!({
            "atomic": atomic,
            "rolledBack": atomic && had_error,
            "ok": !had_error,
            "results": results,
        });
        if had_error {
            Ok(json!({
                "content": [{ "type": "text", "text": payload.to_string() }],
                "isError": true,
            }))
        } else {
            Ok(tool_ok_json(payload))
        }
    }

    fn tool_doc_inspect(&mut self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["comp", "layer", "depth", "time"])?;
        if args.contains_key("layer") {
            let mut p = Map::new();
            for k in ["comp", "layer", "depth", "time"] {
                if let Some(v) = args.get(k) {
                    p.insert(k.to_string(), v.clone());
                }
            }
            return match self.session.dispatch("layer.tree", Value::Object(p)) {
                Ok(tree) => Ok(tool_ok_json(json!({
                    "summary": self.session.summary_json(),
                    "layerTree": tree,
                }))),
                Err(e) => Ok(tool_err_text(e)),
            };
        }
        Ok(tool_ok_json(self.session.summary_json()))
    }

    fn tool_render_preview(&mut self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(
            args,
            &[
                "comp",
                "time",
                "times",
                "count",
                "start",
                "end",
                "columns",
                "max_side",
                "maxSide",
                "output_path",
                "outputPath",
            ],
        )?;
        let comp_id = match self.session.resolve_comp_id(args.get("comp")) {
            Ok(id) => id,
            Err(e) => return Ok(tool_err_text(e)),
        };
        let max_side_u64 = args
            .get("max_side")
            .or_else(|| args.get("maxSide"))
            .and_then(|v| v.as_u64())
            .unwrap_or(960);
        if !(16..=4096).contains(&max_side_u64) {
            return Err((ERR_INVALID_PARAMS, format!("'max_side' must be between 16 and 4096, got {max_side_u64}")));
        }
        let max_side = max_side_u64 as u32;
        let out_path = args
            .get("output_path")
            .or_else(|| args.get("outputPath"))
            .and_then(|v| v.as_str());

        let is_contact = args.contains_key("times") || args.contains_key("count");
        if is_contact {
            let comp_dur = self
                .session
                .project
                .comp_by_id(comp_id)
                .map(|c| c.duration)
                .unwrap_or(10.0);
            let times: Vec<f64> = if let Some(arr) = args.get("times").and_then(|v| v.as_array()) {
                if arr.len() > 36 {
                    return Err((ERR_INVALID_PARAMS, format!("'times' exceeds maximum of 36 frames (got {})", arr.len())));
                }
                let mut ts = Vec::with_capacity(arr.len());
                for v in arr {
                    let Some(t) = v.as_f64() else {
                        return Err((ERR_INVALID_PARAMS, "All 'times' entries must be numbers".to_string()));
                    };
                    ts.push(t);
                }
                ts
            } else {
                let count = args.get("count").and_then(|v| v.as_u64()).unwrap_or(6).clamp(1, 36) as usize;
                let start = args.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let end = args.get("end").and_then(|v| v.as_f64()).unwrap_or(comp_dur);
                (0..count)
                    .map(|i| if count == 1 { start } else { start + (end - start) * (i as f64 / (count - 1) as f64) })
                    .collect()
            };
            if times.is_empty() {
                return Err((ERR_INVALID_PARAMS, "'times' must not be empty".to_string()));
            }
            let started = Instant::now();
            let mut imgs = Vec::with_capacity(times.len());
            let mut labels = Vec::with_capacity(times.len());
            for &t in &times {
                let f = match self.session.render_frame_at(comp_id, t, &RenderOptions::default()) {
                    Ok(f) => f,
                    Err(e) => return Ok(tool_err_text(e)),
                };
                imgs.push(f.color);
                labels.push(format!("{t:.2}s"));
            }
            let cols = args.get("columns").and_then(|v| v.as_u64()).map(|c| c as u32);
            let (sheet, c, r, cw, ch) = match build_contact_sheet(&imgs, cols, Some(&labels), max_side) {
                Ok(v) => v,
                Err(e) => return Ok(tool_err_text(e)),
            };
            let png = match encode_png(&sheet) {
                Ok(b) => b,
                Err(e) => return Ok(tool_err_text(e)),
            };
            let written = if let Some(path_str) = out_path {
                match self.session.io.write_bytes(path_str, &png) {
                    Ok(p) => Some(p.display().to_string()),
                    Err(e) => return Ok(tool_err_text(e)),
                }
            } else {
                None
            };
            let meta = json!({
                "mode": "contact_sheet",
                "compId": comp_id,
                "times": times,
                "columns": c,
                "rows": r,
                "cellWidth": cw,
                "cellHeight": ch,
                "width": sheet.width,
                "height": sheet.height,
                "bytes": png.len(),
                "renderMs": started.elapsed().as_secs_f64() * 1000.0,
                "outputPath": written,
            });
            return Ok(json!({
                "content": [
                    { "type": "image", "data": base64_encode(&png), "mimeType": "image/png" },
                    { "type": "text", "text": meta.to_string() },
                ],
                "isError": false,
            }));
        }

        // Single-frame preview
        let time = args.get("time").and_then(|v| v.as_f64()).unwrap_or(self.session.current_time);
        let started = Instant::now();
        let frame = match self.session.render_frame_at(comp_id, time, &RenderOptions::default()) {
            Ok(f) => f,
            Err(e) => return Ok(tool_err_text(e)),
        };
        let render_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.session.last_render_ms = render_ms;

        let scaled = scale_image_max_side(&frame.color, max_side);
        let png = match encode_png(&scaled) {
            Ok(b) => b,
            Err(e) => return Ok(tool_err_text(e)),
        };
        let written = if let Some(path_str) = out_path {
            match self.session.io.write_bytes(path_str, &png) {
                Ok(p) => Some(p.display().to_string()),
                Err(e) => return Ok(tool_err_text(e)),
            }
        } else {
            None
        };
        let meta = json!({
            "mode": "single_frame",
            "compId": comp_id,
            "time": time,
            "width": scaled.width,
            "height": scaled.height,
            "bytes": png.len(),
            "renderMs": render_ms,
            "outputPath": written,
        });
        Ok(json!({
            "content": [
                { "type": "image", "data": base64_encode(&png), "mimeType": "image/png" },
                { "type": "text", "text": meta.to_string() },
            ],
            "isError": false,
        }))
    }

    fn tool_render_frame(&mut self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["comp", "time", "max_side", "maxSide", "format", "output_path", "outputPath"])?;
        let comp_id = match self.session.resolve_comp_id(args.get("comp")) {
            Ok(id) => id,
            Err(e) => return Ok(tool_err_text(e)),
        };
        let time = args.get("time").and_then(|v| v.as_f64()).unwrap_or(self.session.current_time);
        let max_side_u64 = args
            .get("max_side")
            .or_else(|| args.get("maxSide"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if max_side_u64 != 0 && !(16..=4096).contains(&max_side_u64) {
            return Err((ERR_INVALID_PARAMS, format!("'max_side' must be 0 or between 16 and 4096, got {max_side_u64}")));
        }
        let max_side = max_side_u64 as u32;
        let out_path = args
            .get("output_path")
            .or_else(|| args.get("outputPath"))
            .and_then(|v| v.as_str());
        let ext = args
            .get("format")
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| out_path.and_then(|p| Path::new(p).extension().and_then(|e| e.to_str())).map(String::from))
            .unwrap_or_else(|| "png".to_string());

        let started = Instant::now();
        let mut frame = match self.session.render_frame_at(comp_id, time, &RenderOptions::default()) {
            Ok(f) => f,
            Err(e) => return Ok(tool_err_text(e)),
        };
        let render_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.session.last_render_ms = render_ms;

        if max_side > 0 {
            frame.color = scale_image_max_side(&frame.color, max_side);
        }

        let bytes = match crate::commands::render_cmds::encode_frame_by_ext(&frame, &ext, 92) {
            Ok(b) => b,
            Err(e) => return Ok(tool_err_text(e)),
        };
        let written = if let Some(path_str) = out_path {
            match self.session.io.write_bytes(path_str, &bytes) {
                Ok(p) => Some(p.display().to_string()),
                Err(e) => return Ok(tool_err_text(e)),
            }
        } else {
            None
        };
        let meta = json!({
            "compId": comp_id,
            "time": time,
            "width": frame.color.width,
            "height": frame.color.height,
            "format": ext,
            "bytes": bytes.len(),
            "renderMs": render_ms,
            "outputPath": written,
        });
        let mime = match ext.to_ascii_lowercase().as_str() {
            "png" | "" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            _ => None,
        };
        let mut content = Vec::new();
        if let Some(m) = mime {
            content.push(json!({ "type": "image", "data": base64_encode(&bytes), "mimeType": m }));
        }
        content.push(json!({ "type": "text", "text": meta.to_string() }));
        Ok(json!({ "content": content, "isError": false }))
    }

    fn tool_list_effects(&self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["category", "query", "audio_only", "audioOnly", "limit"])?;
        let cat = args.get("category").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase());
        let q = args.get("query").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase());
        let audio_only = args
            .get("audio_only")
            .or_else(|| args.get("audioOnly"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(500) as usize;

        let mut list = Vec::new();
        for s in effect_catalog() {
            if audio_only && !s.is_audio {
                continue;
            }
            if let Some(ref c) = cat
                && !s.category.to_ascii_lowercase().contains(c)
            {
                continue;
            }
            if let Some(ref qq) = q
                && !s.id.to_ascii_lowercase().contains(qq)
                && !s.name.to_ascii_lowercase().contains(qq)
                && !s.category.to_ascii_lowercase().contains(qq)
            {
                continue;
            }
            list.push(json!({
                "id": s.id,
                "name": s.name,
                "category": s.category,
                "isAudio": s.is_audio,
                "paramCount": s.params.len(),
            }));
            if list.len() >= limit {
                break;
            }
        }
        Ok(tool_ok_json(json!({
            "total": effect_catalog().len(),
            "count": list.len(),
            "effects": list,
        })))
    }

    fn tool_agent_folders(&self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &[])?;
        let read_roots: Vec<String> = self.session.io.read_roots().iter().map(|p| p.display().to_string()).collect();
        let write_roots: Vec<String> = self.session.io.write_roots().iter().map(|p| p.display().to_string()).collect();
        Ok(tool_ok_json(json!({
            "confined": self.session.io.is_confined(),
            "readRoots": read_roots,
            "writeRoots": write_roots,
        })))
    }

    fn tool_run_script(&mut self, args: &Map<String, Value>) -> Result<Value, (i64, String)> {
        reject_unknown_keys(args, &["code", "path"])?;
        if self.session.io.is_confined() {
            return Ok(tool_err_text("run_script is refused while MCP session is confined".to_string()));
        }
        let code = if let Some(c) = args.get("code").and_then(|v| v.as_str()) {
            c.to_string()
        } else if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
            match self.session.io.read_to_string(p) {
                Ok(s) => s,
                Err(e) => return Ok(tool_err_text(e)),
            }
        } else {
            return Err((ERR_INVALID_PARAMS, "run_script requires 'code' or 'path'".to_string()));
        };
        let before = self.session.project.clone();
        match run_script(&code, &mut self.session.project, &self.session.io, None) {
            Ok(res) => {
                self.session.history.push_snapshot("Run Script (MCP)", before);
                self.session.dirty = true;
                self.session.script_windows.extend(res.windows.clone());
                Ok(tool_ok_json(json!({
                    "returnValue": res.return_value,
                    "output": res.output,
                    "undoGroups": res.undo_groups,
                    "windowsCreated": res.windows.len(),
                })))
            }
            Err(e) => {
                self.session.project = before;
                Ok(tool_err_text(e))
            }
        }
    }
}

fn expect_object<'a>(val: &'a Value, ctx: &str) -> Result<&'a Map<String, Value>, (i64, String)> {
    val.as_object()
        .ok_or_else(|| (ERR_INVALID_PARAMS, format!("{ctx} must be a JSON object")))
}

fn reject_unknown_keys(obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), (i64, String)> {
    for k in obj.keys() {
        if !allowed.iter().any(|a| *a == k.as_str()) {
            return Err((ERR_INVALID_PARAMS, format!("Unknown parameter key '{k}'")));
        }
    }
    Ok(())
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn tool_ok_json(val: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": val.to_string() }],
        "isError": false,
    })
}

fn tool_err_text(msg: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg }],
        "isError": true,
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "command_list",
            "description": "List available RattleFX engine commands with optional menu/filter.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "menu": { "type": "string" },
                    "filter": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "list_commands",
            "description": "Alias for command_list.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "menu": { "type": "string" },
                    "filter": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "command_run",
            "description": "Execute a single RattleFX command by ID with JSON params.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "command": { "type": "string" },
                    "id": { "type": "string" },
                    "params": { "type": "object" }
                }
            }
        },
        {
            "name": "execute_command",
            "description": "Alias for command_run.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "command": { "type": "string" },
                    "id": { "type": "string" },
                    "params": { "type": "object" }
                }
            }
        },
        {
            "name": "command_batch",
            "description": "Execute a batch of commands sequentially (with optional atomic rollback).",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["commands"],
                "properties": {
                    "commands": { "type": "array", "items": { "type": "object" } },
                    "atomic": { "type": "boolean" },
                    "stop_on_error": { "type": "boolean" },
                    "stopOnError": { "type": "boolean" }
                }
            }
        },
        {
            "name": "batch",
            "description": "Alias for command_batch.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["commands"],
                "properties": {
                    "commands": { "type": "array", "items": { "type": "object" } },
                    "atomic": { "type": "boolean" },
                    "stop_on_error": { "type": "boolean" },
                    "stopOnError": { "type": "boolean" }
                }
            }
        },
        {
            "name": "doc_inspect",
            "description": "Inspect the project summary and optional layer property tree.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "comp": {},
                    "layer": {},
                    "depth": { "type": "integer" },
                    "time": { "type": "number" }
                }
            }
        },
        {
            "name": "render_preview",
            "description": "Render a single frame preview or a multi-time contact sheet PNG.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "comp": {},
                    "time": { "type": "number" },
                    "times": { "type": "array", "items": { "type": "number" } },
                    "count": { "type": "integer" },
                    "start": { "type": "number" },
                    "end": { "type": "number" },
                    "columns": { "type": "integer" },
                    "max_side": { "type": "integer" },
                    "maxSide": { "type": "integer" },
                    "output_path": { "type": "string" },
                    "outputPath": { "type": "string" }
                }
            }
        },
        {
            "name": "render_frame",
            "description": "Render one frame at time and optionally write PNG/JPEG/EXR/TIFF/TGA/BMP/HDR to disk.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "comp": {},
                    "time": { "type": "number" },
                    "max_side": { "type": "integer" },
                    "maxSide": { "type": "integer" },
                    "format": { "type": "string" },
                    "output_path": { "type": "string" },
                    "outputPath": { "type": "string" }
                }
            }
        },
        {
            "name": "list_effects",
            "description": "List or search the 308 built-in 32-bit float HDR visual and audio effects.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "category": { "type": "string" },
                    "query": { "type": "string" },
                    "audio_only": { "type": "boolean" },
                    "audioOnly": { "type": "boolean" },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "agent_folders",
            "description": "Inspect IoPolicy confinement mode and allowed read/write roots.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }
        },
        {
            "name": "run_script",
            "description": "Execute ExtendScript (.jsx) code against the project (refused when session is confined).",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "code": { "type": "string" },
                    "path": { "type": "string" }
                }
            }
        }
    ])
}

/// Pure-Rust standard Base64 encoder (RFC 4648).
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io_policy::IoPolicy;
    use crate::showcase::ShowcaseKind;

    #[test]
    fn mcp_lifecycle_validation_and_malformed_json_recovery() {
        let mut srv = McpServer::new(StudioSession::with_showcase(ShowcaseKind::AnimatedTitle));

        // Malformed JSON -> -32700 and server stays alive
        let bad: Value = serde_json::from_str(&srv.handle_line("{not valid json").unwrap()).unwrap();
        assert_eq!(bad["error"]["code"], ERR_PARSE);

        // Initialize
        let init = srv
            .handle_request(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test" } }
            }))
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "rattlefx-mcp");

        // Notification produces None
        assert!(srv.handle_request(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })).is_none());

        // Ping
        let ping = srv.handle_request(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).unwrap();
        assert!(ping["result"].is_object());

        // Strict -32602 unknown key rejection in tools/call params & arguments
        let unk_param = srv
            .handle_request(json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "agent_folders", "arguments": {}, "bogus": 1 }
            }))
            .unwrap();
        assert_eq!(unk_param["error"]["code"], ERR_INVALID_PARAMS);

        let unk_arg = srv
            .handle_request(json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "agent_folders", "arguments": { "extraKey": true } }
            }))
            .unwrap();
        assert_eq!(unk_arg["error"]["code"], ERR_INVALID_PARAMS);

        // Resources list & read (rattlefx:// & effectcraft://)
        let rlist = srv.handle_request(json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/list" })).unwrap();
        assert_eq!(rlist["result"]["resources"].as_array().unwrap().len(), 4);

        for uri in ["rattlefx://document", "rattlefx://commands", "effectcraft://document", "effectcraft://commands"] {
            let r = srv
                .handle_request(json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/read", "params": { "uri": uri } }))
                .unwrap();
            assert_eq!(r["result"]["contents"][0]["uri"], uri);
            assert!(!r["result"]["contents"][0]["text"].as_str().unwrap().is_empty());
        }

        // Render preview (single frame + contact sheet)
        let preview = srv
            .handle_request(json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": { "name": "render_preview", "arguments": { "times": [0.2, 1.35], "columns": 2, "max_side": 160 } }
            }))
            .unwrap();
        assert_eq!(preview["result"]["isError"], false);
        assert_eq!(preview["result"]["content"][0]["type"], "image");
        assert_eq!(preview["result"]["content"][0]["mimeType"], "image/png");
    }

    #[test]
    fn mcp_confinement_blocks_escaping_writes_and_scripts() {
        let tmp = std::env::temp_dir().join(format!("rfx_mcp_conf_{}", std::process::id()));
        let allowed = tmp.join("allowed");
        std::fs::create_dir_all(&allowed).unwrap();
        let io = IoPolicy::confined(&allowed, &allowed).unwrap();
        let mut srv = McpServer::new(StudioSession::with_io(io));

        // run_script refused under confinement
        let scr = srv
            .handle_request(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "run_script", "arguments": { "code": "1 + 1" } }
            }))
            .unwrap();
        assert_eq!(scr["result"]["isError"], true);

        // Escaping render_frame output_path refused under confinement
        let esc = srv
            .handle_request(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "render_frame", "arguments": { "output_path": "/tmp/outside_rfx_escape.png", "max_side": 64 } }
            }))
            .unwrap();
        assert_eq!(esc["result"]["isError"], true);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
