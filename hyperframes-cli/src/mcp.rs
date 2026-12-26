//! MCP server: the engine's tools plus `hf_*` tools, all on one open HTML project.

mod hf;
mod schema;

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hyperframes_server::fonts::load_project_fonts;
use hyperframes_server::render::NO_ELEMENTS;
use hyperframes_server::store::{bridge_can_patch, command_error, denied, guard_command};
use hyperframes_server::{Change, HfError, ProjectStore, client, inspect};
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::mcp::{ERR_INTERNAL, ERR_INVALID_PARAMS, ERR_PARSE, McpServer};
use rattlefx_engine::session::StudioSession;
use serde_json::{Map, Value, json};

use crate::cli::McpArgs;
use crate::output::CmdResult;

/// MCP's code for a resource that does not exist, here because no project is open.
const ERR_RESOURCE_NOT_FOUND: i64 = -32002;

const INSTRUCTIONS: &str = "Edits HyperFrames HTML video projects and renders them natively. Open a project with \
    hf_open_html, inspect it with hf_timeline or hf_get_html, edit it with hf_patch_html or hf_add_block, check it \
    with hf_lint and hf_snapshot, then export with hf_render_video. hf_undo reverts any edit, including command_run.";

type Rpc = Result<Value, (i64, String)>;

pub fn run(a: &McpArgs) -> CmdResult {
    let io_error = |e: std::io::Error| HfError::new("io-error", e.to_string());
    let cwd = std::env::current_dir().map_err(io_error)?;
    let roots = |given: &[PathBuf]| -> Vec<PathBuf> {
        if given.is_empty() { vec![cwd.clone()] } else { given.iter().map(|p| cwd.join(p)).collect() }
    };
    let io = IoPolicy::with_roots(&roots(&a.read_root), &roots(&a.write_root))
        .map_err(|e| HfError::new("invalid-root", e))?;
    let mut server = Server::new(io, a.studio_ws.clone());
    if let Some(project) = &a.project {
        server.open_path(&cwd.join(project))?;
    }
    let (sender, incoming) = channel();
    let pending = Arc::new(Pending::default());
    let reader_pending = Arc::clone(&pending);
    std::thread::spawn(move || read_messages(std::io::stdin().lock(), &sender, &reader_pending));
    server.serve(&incoming, &pending, std::io::stdout().lock()).map_err(io_error)?;
    // Not a report: with --json that would print a line that is not a protocol message.
    std::process::exit(0)
}

/// The received requests that have no answer yet, in order; the first one may be running.
#[derive(Default)]
struct Pending(Mutex<VecDeque<(Value, Arc<AtomicBool>)>>);

impl Pending {
    fn requests(&self) -> MutexGuard<'_, VecDeque<(Value, Arc<AtomicBool>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, id: Value) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        self.requests().push_back((id, Arc::clone(&cancel)));
        cancel
    }

    fn cancel(&self, id: &Value) {
        for (_, cancel) in self.requests().iter().filter(|(pending, _)| pending == id) {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Removes the first request; later cancellations of it have no effect.
    fn finish_first(&self) {
        self.requests().pop_front();
    }
}

/// One line of input. `cancel` is set for requests, which are also in [`Pending`].
const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;

struct Incoming {
    message: Result<Value, String>,
    oversized: bool,
    cancel: Option<Arc<AtomicBool>>,
}

/// Reads one newline-terminated line up to `limit` bytes, draining excess bytes without OOM.
fn read_line_bounded(reader: &mut impl BufRead, limit: usize) -> std::io::Result<Option<(Vec<u8>, bool)>> {
    let mut out = Vec::new();
    let mut oversized = false;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return if out.is_empty() && !oversized { Ok(None) } else { Ok(Some((out, oversized))) };
        }
        if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            if !oversized {
                if out.len() + nl + 1 > limit {
                    oversized = true;
                    out.clear();
                } else {
                    out.extend_from_slice(&buf[..=nl]);
                }
            }
            reader.consume(nl + 1);
            return Ok(Some((out, oversized)));
        }
        let n = buf.len();
        if !oversized {
            if out.len() + n > limit {
                oversized = true;
                out.clear();
            } else {
                out.extend_from_slice(buf);
            }
        }
        reader.consume(n);
    }
}

/// Runs on its own thread, so that a cancellation is seen while a request runs or waits.
fn read_messages(mut reader: impl BufRead, sender: &Sender<std::io::Result<Incoming>>, pending: &Pending) {
    loop {
        let incoming = match read_line_bounded(&mut reader, MAX_MCP_LINE_BYTES) {
            Ok(None) => return,
            Ok(Some((_, true))) => Ok(Incoming {
                message: Err(format!("Request line exceeds {MAX_MCP_LINE_BYTES}-byte limit")),
                oversized: true,
                cancel: None,
            }),
            Ok(Some((line, false))) if line.trim_ascii().is_empty() => continue,
            Ok(Some((line, false))) => {
                let message = serde_json::from_slice::<Value>(&line).map_err(|e| e.to_string());
                let id = message.as_ref().ok().and_then(|m| m.get("id"));
                if let Ok(m) = &message
                    && id.is_none()
                    && m["method"] == "notifications/cancelled"
                {
                    if let Some(id) = m["params"].get("requestId") {
                        pending.cancel(id);
                    }
                    continue;
                }
                let cancel = id.map(|id| pending.add(id.clone()));
                Ok(Incoming { message, oversized: false, cancel })
            }
            Err(e) => Err(e),
        };
        let failed = incoming.is_err();
        if sender.send(incoming).is_err() || failed {
            return;
        }
    }
}

struct Server {
    /// Its session is a mirror of the store's for read-only tools; see [`Server::sync_mirror`].
    engine: McpServer,
    mirrored_revision: Option<u64>,
    store: Option<ProjectStore>,
    io: IoPolicy,
    studio_ws: Option<String>,
    /// Set when the client cancels the running request.
    cancel: Arc<AtomicBool>,
}

impl Server {
    fn new(io: IoPolicy, studio_ws: Option<String>) -> Self {
        Self {
            engine: McpServer::new(StudioSession::with_io(io.clone())),
            mirrored_revision: None,
            store: None,
            io,
            studio_ws,
            cancel: Arc::default(),
        }
    }

    /// Answers every message in order until the reader has ended and the queue is empty.
    fn serve(
        &mut self,
        incoming: &Receiver<std::io::Result<Incoming>>,
        pending: &Pending,
        mut writer: impl Write,
    ) -> std::io::Result<()> {
        for next in incoming {
            let Incoming { message, oversized, cancel } = next?;
            let is_request = cancel.is_some();
            self.cancel = cancel.unwrap_or_default();
            let response = match message {
                _ if self.is_cancelled() => None,
                Ok(request) => self.handle(request),
                Err(e) if oversized => Some(error_response(Value::Null, -32600, &e)),
                Err(e) => Some(error_response(Value::Null, ERR_PARSE, &format!("Parse error: {e}"))),
            };
            if is_request {
                pending.finish_first();
            }
            if let Some(response) = response.filter(|_| !self.is_cancelled()) {
                writeln!(writer, "{response}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn handle(&mut self, mut request: Value) -> Option<Value> {
        // Clients attach `_meta` (such as a progress token) to any request; the engine rejects unknown keys.
        if let Some(params) = request.get_mut("params").and_then(Value::as_object_mut) {
            params.remove("_meta");
        }
        let method = request.get("method").and_then(Value::as_str).unwrap_or_default().to_string();
        let ours = matches!(
            method.as_str(),
            "initialize" | "tools/list" | "tools/call" | "resources/list" | "resources/read"
        );
        if !ours || request.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return self.engine.handle_request(request);
        }
        // Notifications (missing `id`) must never invoke mutating tool calls.
        let id = request.get("id")?.clone();
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        let result = match method.as_str() {
            "tools/call" => self.call_tool(params),
            "resources/read" => self.read_resource(params),
            _ => engine_call(&mut self.engine, &method, params).map(|r| extend(&method, r)),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => error_response(id, code, &message),
        })
    }

    fn call_tool(&mut self, params: Value) -> Rpc {
        let obj = params.as_object().ok_or_else(|| invalid("tools/call params must be a JSON object"))?;
        let name = obj.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let empty = json!({});
        let args = obj.get("arguments").unwrap_or(&empty);

        let listed = extend("tools/list", engine_call(&mut self.engine, "tools/list", json!({}))?);
        let tool = listed["tools"].as_array().into_iter().flatten().find(|t| t["name"] == name.as_str());
        // The engine reports an unknown or missing name.
        let Some(tool) = tool else { return engine_call(&mut self.engine, "tools/call", params) };
        schema::validate(&tool["inputSchema"], args, &name).map_err(|e| invalid(&e))?;
        if let Some(key) = obj.keys().find(|k| !matches!(k.as_str(), "name" | "arguments")) {
            return Err(invalid(&format!("Unknown parameter key '{key}'")));
        }
        let args = args.as_object().ok_or_else(|| invalid("arguments must be a JSON object"))?;

        if name.starts_with("hf_") {
            return self.call_hf(&name, args);
        }
        let result = match name.as_str() {
            "command_list" | "list_commands" | "list_effects" | "agent_folders" => {
                return engine_call(&mut self.engine, "tools/call", params);
            }
            "command_run" | "execute_command" | "command_batch" | "batch" | "run_script" => {
                self.mutate(&name, args, &params)
            }
            _ => self.check_output(args).and_then(|()| self.sync_mirror()).map(|()| {
                let result = engine_call(&mut self.engine, "tools/call", params.clone()).map(structured_error)?;
                Ok(match name.as_str() {
                    "doc_inspect" => self.with_history(result, "content"),
                    "render_preview" | "render_frame" => with_stub_warning(result),
                    _ => result,
                })
            }),
        };
        result.unwrap_or_else(|e| Ok(tool_error(&e)))
    }

    /// Runs an engine tool that may edit the project, inside the store's transaction.
    ///
    /// Scripts could replace the project too, but the engine refuses them in a confined session,
    /// and this server's sessions always are.
    fn mutate(&mut self, tool: &str, args: &Map<String, Value>, params: &Value) -> Result<Rpc, HfError> {
        let batch = args.get("commands").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object);
        for command in batch.chain([args]) {
            for id in ["command", "id"].iter().filter_map(|k| command.get(*k)?.as_str()) {
                guard_command(id)?;
            }
        }
        self.project()?.guard_outputs(&params["arguments"])?;
        let command = args.get("command").or_else(|| args.get("id")).and_then(Value::as_str);
        // The engine's own history knows nothing of HTML edits, so undo belongs to the store.
        match command {
            Some("edit.undo") => return self.step(true).map(|v| Ok(tool_ok(&v))),
            Some("edit.redo") => return self.step(false).map(|v| Ok(tool_ok(&v))),
            _ => {}
        }
        let engine = &mut self.engine;
        let store = self.store.as_mut().ok_or_else(no_project)?;
        let (rpc, change) = store.with_session(command.unwrap_or(tool), |session| {
            // An `edit.undo` inside a batch may only reach steps of that batch.
            session.history.clear();
            std::mem::swap(&mut engine.session, session);
            let rpc = engine_call(engine, "tools/call", params.clone());
            std::mem::swap(&mut engine.session, session);
            rpc
        })?;
        let change = self.notify(change);
        Ok(rpc.map(structured_error).map(|mut result| {
            if change.changed
                && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
            {
                content.push(json!({ "type": "text", "text": json!(change).to_string() }));
            }
            result
        }))
    }

    /// The open project, including edits other programs made to its file.
    fn project(&mut self) -> Result<&ProjectStore, HfError> {
        let store = self.store.as_mut().ok_or_else(no_project)?;
        if let Err(e) = store.reload_from_disk() {
            return Err(unreadable(store.path(), e));
        }
        Ok(store)
    }

    /// Gives read-only engine tools the current project. The store lends its session mutably only
    /// inside a transaction, which copies the project; a mirror copies once per change instead.
    fn sync_mirror(&mut self) -> Result<(), HfError> {
        self.project()?;
        let store = self.store.as_ref().ok_or_else(no_project)?;
        let (from, to) = (store.session(), &mut self.engine.session);
        if self.mirrored_revision != Some(store.revision()) {
            to.project = from.project.clone();
            self.mirrored_revision = Some(store.revision());
        }
        to.current_time = from.current_time;
        to.selected_layers.clone_from(&from.selected_layers);
        to.selected_properties.clone_from(&from.selected_properties);
        Ok(())
    }

    /// Puts the store's undo state into an engine document summary, whose own history is unused.
    fn with_history(&self, mut result: Value, list: &str) -> Value {
        let text = &mut result[list][0]["text"];
        if let Some(store) = &self.store
            && let Ok(mut body) = serde_json::from_str::<Value>(text.as_str().unwrap_or_default())
            && let Some(outer) = body.as_object_mut()
        {
            let summary = if outer.contains_key("summary") { &mut body["summary"] } else { &mut body };
            for (key, value) in [
                ("canUndo", json!(store.undo_label().is_some())),
                ("canRedo", json!(store.redo_label().is_some())),
                ("undoLabel", json!(store.undo_label())),
                ("redoLabel", json!(store.redo_label())),
            ] {
                if let Some(slot) = summary.get_mut(key) {
                    *slot = value;
                }
            }
            *text = json!(body.to_string());
        }
        result
    }

    fn open_path(&mut self, path: &Path) -> Result<(), HfError> {
        if let Ok(path) = self.io.check_read(path) {
            load_project_fonts(&path);
        }
        self.install(ProjectStore::open(path, self.io.clone())?);
        Ok(())
    }

    fn open_html(&mut self, html: String) -> Result<(), HfError> {
        let base = self.io.read_roots().first().cloned();
        self.install(ProjectStore::from_html(html, base, self.io.clone())?);
        Ok(())
    }

    fn install(&mut self, store: ProjectStore) {
        self.mirrored_revision = None;
        self.store = Some(store);
    }

    fn step(&mut self, back: bool) -> Result<Value, HfError> {
        self.project()?;
        let store = self.store.as_mut().ok_or_else(no_project)?;
        let change = if back { store.undo()? } else { store.redo()? };
        Ok(json!(self.notify(change)))
    }

    /// Tells the studio about a change to the file. The edit is already saved, so a studio that
    /// does not answer is only a warning.
    fn notify(&self, mut change: Change) -> Change {
        if change.html_changed
            && let Some(ws) = &self.studio_ws
            && let Some(path) = self.store.as_ref().and_then(ProjectStore::path)
            && let Err(e) = client::notify_reload(ws, path)
        {
            change.warnings.push(format!("The edit is saved, but the studio at {ws} was not notified: {e}"));
        }
        change
    }

    /// Refuses a bad output path before any time is spent on rendering.
    fn check_output(&self, args: &Map<String, Value>) -> Result<(), HfError> {
        for path in ["output_path", "outputPath"].iter().filter_map(|k| args.get(*k)?.as_str()) {
            self.io.check_write(path).map_err(denied)?;
        }
        self.store.as_ref().map_or(Ok(()), |s| s.guard_outputs(&Value::Object(args.clone())))
    }

    fn read_resource(&mut self, params: Value) -> Rpc {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or_default().to_string();
        let missing = |e: HfError| {
            let hint = e.hint.map(|h| format!(". {h}")).unwrap_or_default();
            (ERR_RESOURCE_NOT_FOUND, format!("{}{hint}", e.message))
        };
        if !uri.starts_with("hyperrattle://") {
            if !uri.ends_with("://document") {
                return engine_call(&mut self.engine, "resources/read", params);
            }
            self.sync_mirror().map_err(missing)?;
            let result = engine_call(&mut self.engine, "resources/read", params)?;
            return Ok(self.with_history(result, "contents"));
        }
        if let Some(key) = params.as_object().and_then(|p| p.keys().find(|k| *k != "uri")) {
            return Err(invalid(&format!("Unknown parameter key '{key}'")));
        }
        let (mime, text) = match uri.as_str() {
            "hyperrattle://html" => ("text/html", self.project().map_err(missing)?.html().to_string()),
            "hyperrattle://composition" => {
                let store = self.project().map_err(missing)?;
                let body = json!({
                    "revision": store.revision(),
                    "info": inspect::info_json(store.doc(), store.path()),
                    "timeline": inspect::timeline_json(store.doc()),
                    "canUndo": store.undo_label().is_some(),
                    "canRedo": store.redo_label().is_some(),
                });
                ("application/json", body.to_string())
            }
            "hyperrattle://effects" => ("application/json", inspect::effects_json(None, None).to_string()),
            "hyperrattle://commands" => ("application/json", inspect::commands_json(None, None).to_string()),
            _ => return Err(invalid(&format!("Unknown resource URI '{uri}'"))),
        };
        Ok(json!({ "contents": [{ "uri": uri, "mimeType": mime, "text": text }] }))
    }
}

/// Adds this server's identity, tools or resources to the engine's answer.
fn extend(method: &str, mut result: Value) -> Value {
    let (key, more) = match method {
        "tools/list" => ("tools", hf::tools()),
        "resources/list" => ("resources", resources()),
        _ => {
            result["serverInfo"] = json!({ "name": "hyperrattle-mcp", "version": env!("CARGO_PKG_VERSION") });
            result["instructions"] = json!(INSTRUCTIONS);
            return result;
        }
    };
    if let (Some(list), Value::Array(more)) = (result.get_mut(key).and_then(Value::as_array_mut), more) {
        list.extend(more);
    }
    result
}

fn resources() -> Value {
    json!([
        {
            "uri": "hyperrattle://composition",
            "name": "Open composition",
            "description": "Size, duration, variables, timeline and undo state of the open HTML project.",
            "mimeType": "application/json",
        },
        {
            "uri": "hyperrattle://html",
            "name": "Composition HTML",
            "description": "The HTML source of the open project.",
            "mimeType": "text/html",
        },
        {
            "uri": "hyperrattle://effects",
            "name": "Effect catalog",
            "description": "Every effect with its parameters and a data-fx snippet. Large; list_effects searches it.",
            "mimeType": "application/json",
        },
        {
            "uri": "hyperrattle://commands",
            "name": "Command catalog",
            "description": "Every engine command with its parameter schema. Large; command_list searches it.",
            "mimeType": "application/json",
        },
    ])
}

fn engine_call(engine: &mut McpServer, method: &str, params: Value) -> Rpc {
    let request = json!({ "jsonrpc": "2.0", "id": 0, "method": method, "params": params });
    let mut response =
        engine.handle_request(request).ok_or_else(|| (ERR_INTERNAL, format!("No answer to '{method}'")))?;
    if let Some(error) = response.get("error") {
        let message = error["message"].as_str().unwrap_or_default().to_string();
        return Err((error["code"].as_i64().unwrap_or(ERR_INTERNAL), message));
    }
    Ok(response["result"].take())
}

fn no_project() -> HfError {
    HfError::new("no-project", "No project is open")
        .with_hint("Call hf_open_html with the path of a project directory or .html file, or with html")
}

/// Says how to continue when the open project's file is gone or no longer a valid project.
fn unreadable(path: Option<&Path>, e: HfError) -> HfError {
    let Some(path) = path.filter(|_| e.code != "lock-timeout") else { return e };
    let path = path.display();
    let next = format!(
        "Restore or repair {path}, then call the tool again; it reads the file each time. \
         To work on another project, call hf_open_html"
    );
    let hint = match e.hint {
        // Advice for a path argument, which this call does not have.
        Some(hint) if !hint.starts_with("Use a path") => format!("{hint}. {next}"),
        _ => next,
    };
    HfError::new(e.code, format!("The open project {path} cannot be loaded: {}", e.message)).with_hint(hint)
}

/// The engine's render tools do not know that a stub bridge left the project empty.
fn with_stub_warning(mut result: Value) -> Value {
    if !bridge_can_patch()
        && result["isError"] != true
        && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
    {
        content.push(json!({ "type": "text", "text": json!({ "warnings": [NO_ELEMENTS] }).to_string() }));
    }
    result
}

fn invalid(message: &str) -> (i64, String) {
    (ERR_INVALID_PARAMS, message.to_string())
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_ok(body: &Value) -> Value {
    json!({ "content": [{ "type": "text", "text": body.to_string() }], "isError": false })
}

fn tool_error(e: &HfError) -> Value {
    let body = json!({ "ok": false, "error": e });
    json!({ "content": [{ "type": "text", "text": body.to_string() }], "isError": true })
}

/// The engine reports most failures as plain text; agents get the same shape from every tool.
fn structured_error(result: Value) -> Value {
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    if result["isError"] != true || text.starts_with('{') {
        return result;
    }
    tool_error(&command_error(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyperframes_bridge::parse_html;
    use hyperframes_server::store::check_assets;

    /// Built by hand because the stub bridge finds no elements in any HTML.
    #[test]
    fn asset_references_stay_inside_the_read_roots() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("hf-mcp-assets-{}", std::process::id()));
        std::fs::create_dir_all(root.join("assets"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", root.join("assets/link"))?;
        let io = IoPolicy::confined(&root, &root)?;
        let check = |src: &str, background: &str| -> Result<Result<(), HfError>, Box<dyn std::error::Error>> {
            let mut doc = parse_html("<div data-composition-id=\"main\"></div>", None)?;
            doc.elements = vec![serde_json::from_value(json!({
                "id": "a", "hf_id": "a", "tag": "img", "kind": "image", "name": "a",
                "start": 0.0, "duration": 1.0, "track_index": 0, "src": src, "style": { "background": background },
            }))?];
            Ok(check_assets(&doc, Some(&root), &io))
        };
        for ok in ["assets/logo.png", "https://example.com/a.png", "data:image/png;base64,AA=="] {
            assert_eq!(check(ok, "url('assets/bg.png')")?, Ok(()), "{ok}");
        }
        let mut bad_paths = vec!["../../etc/passwd", "/etc/passwd", "file:///etc/passwd", "%2e%2e/x.png"];
        #[cfg(unix)]
        bad_paths.push("assets/link/passwd");
        for bad in bad_paths {
            assert_eq!(check(bad, "")?.map_err(|e| e.code), Err("access-denied".to_string()), "{bad}");
            let css = format!("#fff url(\"{bad}\") no-repeat");
            assert_eq!(check("", &css)?.map_err(|e| e.code), Err("access-denied".to_string()), "{css}");
        }
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}
