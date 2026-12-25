//! Drives the real binary over stdio.

use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use hyperframes_server::store::bridge_can_patch;
use serde_json::{Value, json};

type Test = Result<(), Box<dyn Error>>;

const HTML: &str = r#"<!doctype html><html><body>
<div id="root" data-composition-id="main" data-start="0" data-duration="2" data-width="320" data-height="180" data-fps="10">
<h1 id="title" class="clip" data-start="0" data-duration="2" data-track-index="0">Hello</h1>
</div></body></html>"#;

struct Mcp {
    dir: PathBuf,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Mcp {
    /// Starts the server in `<tmp>/work`, which holds `index.html`; `<tmp>/secret.html` is outside.
    fn start(name: &str, args: &[&str]) -> Result<Self, Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("hf-mcp-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join("work"))?;
        let dir = fs::canonicalize(dir)?;
        fs::write(dir.join("work/index.html"), HTML)?;
        fs::write(dir.join("secret.html"), HTML)?;
        let mut child = Command::new(env!("CARGO_BIN_EXE_hyperframes"))
            .arg("mcp")
            .args(args)
            .current_dir(dir.join("work"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        Ok(Self { dir, child, stdin, stdout })
    }

    fn send(&mut self, line: &[u8]) -> Test {
        self.stdin.write_all(line)?;
        self.stdin.write_all(b"\n")?;
        Ok(self.stdin.flush()?)
    }

    fn receive(&mut self) -> Result<Value, Box<dyn Error>> {
        let mut line = String::new();
        self.stdout.read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, Box<dyn Error>> {
        self.send(json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }).to_string().as_bytes())?;
        let response = self.receive()?;
        assert_eq!(response["id"], 7, "{response}");
        Ok(response)
    }

    fn tool(&mut self, name: &str, args: Value) -> Result<Value, Box<dyn Error>> {
        Ok(self.rpc("tools/call", json!({ "name": name, "arguments": args }))?["result"].take())
    }

    /// The JSON body of a tool call that must succeed.
    fn ok(&mut self, name: &str, args: Value) -> Result<Value, Box<dyn Error>> {
        let result = self.tool(name, args)?;
        assert_eq!(result["isError"], false, "{name}: {result}");
        let content = result["content"].as_array().ok_or("no content")?;
        let text = content.iter().find_map(|c| c["text"].as_str()).ok_or("no text")?;
        Ok(serde_json::from_str(text)?)
    }

    /// The error code of a tool call that must fail as an operation.
    fn fails(&mut self, name: &str, args: Value) -> Result<String, Box<dyn Error>> {
        let result = self.tool(name, args.clone())?;
        assert_eq!(result["isError"], true, "{name} {args}: {result}");
        let body: Value = serde_json::from_str(result["content"][0]["text"].as_str().ok_or("no text")?)?;
        assert_eq!(body["ok"], false);
        Ok(body["error"]["code"].as_str().ok_or("no code")?.to_string())
    }

    fn html(&mut self) -> Result<String, Box<dyn Error>> {
        Ok(self.ok("hf_get_html", json!({}))?["html"].as_str().ok_or("no html")?.to_string())
    }

    fn stop(mut self) -> Test {
        drop(self.stdin);
        assert!(self.child.wait()?.success());
        let mut rest = String::new();
        self.stdout.read_line(&mut rest)?;
        assert_eq!(rest, "", "stdout carries only protocol messages");
        Ok(fs::remove_dir_all(&self.dir)?)
    }
}

#[test]
fn protocol() -> Test {
    let mut s = Mcp::start("protocol", &["--json"])?;
    let init = s.rpc(
        "initialize",
        json!({ "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }),
    )?;
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(init["result"]["serverInfo"]["name"], "hyperrattle-mcp");

    // Neither notification may produce a line: the next answer must be the one to tools/list.
    s.send(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)?;
    s.send(br#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"hf_lint"}}"#)?;
    let list = s.rpc("tools/list", json!({}))?;
    let tools = list["result"]["tools"].as_array().ok_or("no tools")?;
    assert_eq!(tools.len(), 22);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{tool}");
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()), "{tool}");
    }

    for bad in [&b"{not json"[..], b"\"\xff\xfe\""] {
        s.send(bad)?;
        assert_eq!(s.receive()?["error"]["code"], -32700);
    }
    assert_eq!(s.rpc("prompts/list", json!({}))?["error"]["code"], -32601);
    for params in [
        json!({ "name": "nope" }),
        json!({ "name": "hf_lint", "arguments": { "bogus": 1 } }),
        json!({ "name": "hf_lint", "bogus": 1 }),
        json!({ "name": "hf_patch_html", "arguments": {} }),
        json!({ "name": "hf_patch_html", "arguments": { "ops": "x" } }),
        json!({ "name": "hf_patch_html", "arguments": { "ops": [{ "op": "nope" }] } }),
        json!({ "name": "hf_patch_html", "arguments": { "ops": [{ "op": "set_timing", "element_id": "a", "begin": 1 }] } }),
        json!({ "name": "hf_open_html", "arguments": {} }),
        json!({ "name": "hf_open_html", "arguments": { "path": ".", "html": "x" } }),
        json!({ "name": "hf_snapshot", "arguments": { "time": 0, "count": 2 } }),
        json!({ "name": "render_frame", "arguments": { "time": "soon" } }),
    ] {
        assert_eq!(s.rpc("tools/call", params.clone())?["error"]["code"], -32602, "{params}");
    }

    // Before a project is open.
    for tool in ["hf_get_html", "hf_lint", "hf_timeline", "hf_undo", "hf_snapshot", "doc_inspect", "render_preview"] {
        assert_eq!(s.fails(tool, json!({}))?, "no-project", "{tool}");
    }
    assert_eq!(s.fails("command_run", json!({ "command": "layer.newSolid" }))?, "no-project");
    assert!(s.rpc("resources/read", json!({ "uri": "hyperrattle://html" }))?["error"].is_object());

    // Real clients attach `_meta` to calls.
    let meta = s.rpc("tools/call", json!({ "name": "agent_folders", "_meta": { "progressToken": 1 } }))?;
    assert_eq!(meta["result"]["isError"], false, "{meta}");
    s.stop()
}

#[test]
fn every_hf_tool_and_resource() -> Test {
    let mut s = Mcp::start("tools", &[])?;
    let index = s.dir.join("work/index.html");
    let opened = s.ok("hf_open_html", json!({ "path": "." }))?;
    assert_eq!(opened["info"]["path"], index.display().to_string());
    assert_eq!(s.html()?, HTML);
    assert!(s.ok("hf_lint", json!({}))?["findings"].is_array());
    assert!(s.ok("hf_timeline", json!({}))?["tracks"].is_array());

    let patch = json!({ "ops": [{ "op": "set_text", "element_id": "title", "text": "Patched" }] });
    let block = json!({ "block": "kinetic-title", "text": "Added", "duration": 1 });
    if bridge_can_patch() {
        assert_eq!(s.ok("hf_patch_html", patch)?["htmlChanged"], true);
        assert!(fs::read_to_string(&index)?.contains("Patched"));
        let added = s.ok("hf_add_block", block)?;
        let id = added["elementIds"][0].as_str().ok_or("no element id")?;
        assert!(fs::read_to_string(&index)?.contains(id));
        s.ok("hf_undo", json!({}))?;
        s.ok("hf_undo", json!({}))?;
    } else {
        assert_eq!(s.fails("hf_patch_html", patch)?, "bridge-unavailable");
        // `not-built` until the block catalog is merged.
        let code = s.fails("hf_add_block", block)?;
        assert!(code == "bridge-unavailable" || code == "not-built", "{code}");
    }
    assert_eq!(fs::read_to_string(&index)?, HTML);

    // An edit on disk is visible to every tool at once, and can be undone.
    let edited = HTML.replace("Hello", "From disk");
    fs::write(&index, &edited)?;
    assert_eq!(s.html()?, edited);
    s.ok("hf_undo", json!({}))?;
    assert_eq!(fs::read_to_string(&index)?, HTML);
    s.ok("hf_redo", json!({}))?;
    assert_eq!(fs::read_to_string(&index)?, edited);

    let shot = s.tool("hf_snapshot", json!({ "count": 2, "max_side": 200, "output_path": "out/sheet.png" }))?;
    assert_eq!(shot["content"][0]["mimeType"], "image/png", "{shot}");
    assert!(shot["content"][0]["data"].as_str().is_some_and(|d| d.starts_with("iVBORw0KGgo")));
    let meta: Value = serde_json::from_str(shot["content"][1]["text"].as_str().ok_or("no meta")?)?;
    assert!(meta["width"].as_u64().is_some_and(|w| w <= 200), "{meta}");
    assert_eq!(fs::read(s.dir.join("work/out/sheet.png"))?.len() as u64, meta["bytes"]);

    let video = json!({ "output_path": "out/v.mp4", "end": 0.2, "scale": 0.25, "quality": "draft", "backend": "cpu" });
    let video = s.ok("hf_render_video", video)?;
    assert_eq!(fs::metadata(s.dir.join("work/out/v.mp4"))?.len(), video["bytes"].as_u64().ok_or("no size")?);
    assert!(video["timings"]["render_ms"].is_number());

    let resources = s.rpc("resources/list", json!({}))?;
    let resources = resources["result"]["resources"].as_array().ok_or("no resources")?.clone();
    assert_eq!(resources.len(), 8);
    for resource in resources {
        let read = s.rpc("resources/read", json!({ "uri": resource["uri"] }))?;
        let content = &read["result"]["contents"][0];
        assert_eq!(content["mimeType"], resource["mimeType"]);
        assert!(content["text"].as_str().is_some_and(|t| !t.is_empty()), "{resource}");
    }
    let document = s.rpc("resources/read", json!({ "uri": "rattlefx://document" }))?;
    assert!(document["result"]["contents"][0]["text"].as_str().is_some_and(|t| t.contains("\"canUndo\":true")));
    s.stop()
}

#[test]
fn one_history_across_html_and_engine_edits() -> Test {
    let mut s = Mcp::start("history", &["--project", ".", "--studio-ws", "ws://127.0.0.1:1/ws"])?;
    let index = s.dir.join("work/index.html");
    let layers = |s: &mut Mcp| -> Result<usize, Box<dyn Error>> {
        let list = s.ok("command_run", json!({ "command": "layer.list" }))?;
        let layers = list.as_array().or_else(|| list["layers"].as_array()).ok_or(format!("no layers: {list}"))?;
        Ok(layers.len())
    };
    let initial = layers(&mut s)?;

    let edited = HTML.replace("Hello", "Changed");
    fs::write(&index, &edited)?;
    let result = s.tool("command_run", json!({ "command": "layer.newSolid", "params": { "name": "Hero" } }))?;
    assert_eq!(result["isError"], false, "{result}");
    let change: Value = serde_json::from_str(result["content"][1]["text"].as_str().ok_or("no change")?)?;
    assert_eq!(change["changed"], true);
    // Either the studio is unreachable or the bridge did not write the layer to HTML.
    let expected = if change["htmlChanged"] == true { "was not notified" } else { "not saved" };
    assert!(change["warnings"].to_string().contains(expected), "{change}");
    assert_eq!(layers(&mut s)?, initial + 1);
    assert!(s.tool("doc_inspect", json!({}))?.to_string().contains("Hero"), "read-only tools see the edit");

    s.ok("command_run", json!({ "command": "edit.undo" }))?;
    assert_eq!(layers(&mut s)?, initial);
    assert!(!s.tool("doc_inspect", json!({}))?.to_string().contains("Hero"));
    assert_eq!(s.html()?, edited);
    let undone = s.ok("hf_undo", json!({}))?;
    assert_eq!(undone["htmlChanged"], true);
    assert_eq!(undone["warnings"].as_array().map(Vec::len), Some(1), "studio unreachable: {undone}");
    assert_eq!(fs::read_to_string(&index)?, HTML);
    assert_eq!(s.fails("hf_undo", json!({}))?, "nothing-to-undo");
    s.ok("hf_redo", json!({}))?;
    s.ok("hf_redo", json!({}))?;
    assert_eq!(layers(&mut s)?, initial + 1);

    // A failed atomic batch leaves nothing behind.
    let batch = json!({ "atomic": true, "commands": [{ "command": "layer.newSolid" }, { "command": "no.such" }] });
    assert_eq!(s.tool("command_batch", batch)?["isError"], true);
    assert_eq!(layers(&mut s)?, initial + 1);

    // The project cannot be replaced or overwritten.
    let before = s.html()?;
    for id in ["file.new", "file.open", "file.close", "app.openShowcase", "file.importAep"] {
        assert_eq!(s.fails("command_run", json!({ "command": id }))?, "command-refused", "{id}");
        let batch = json!({ "commands": [{ "command": "layer.newSolid" }, { "id": id }] });
        assert_eq!(s.fails("batch", batch)?, "command-refused", "{id}");
    }
    s.fails("run_script", json!({ "code": "app.newProject()" }))?;
    s.fails("command_run", json!({ "command": "script.run", "params": { "code": "app.newProject()" } }))?;
    let save = json!({ "command": "file.saveAs", "params": { "path": "index.html" } });
    assert_eq!(s.fails("command_run", save)?, "output-is-project");
    assert_eq!(s.fails("render_frame", json!({ "output_path": "index.html" }))?, "output-is-project");
    assert_eq!(layers(&mut s)?, initial + 1);
    assert_eq!(s.html()?, before);
    s.stop()
}

fn call(id: Value, tool: &str, args: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string()
}

fn cancel(id: Value) -> String {
    json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }).to_string()
}

/// 480 frames, which take far longer than the messages that follow.
fn long_render(output: &str) -> Value {
    json!({ "output_path": output, "end": 2, "fps": 240, "scale": 1.0, "backend": "cpu" })
}

#[test]
fn cancelled_requests_stop_and_stay_silent() -> Test {
    let mut s = Mcp::start("cancel", &["--project", "."])?;
    fs::write(s.dir.join("work/index.html"), HTML.replace(r#"data-width="320" data-height="180""#, r#"data-width="1920" data-height="1080""#))?;
    s.ok("hf_open_html", json!({ "path": "index.html" }))?;
    let out = s.dir.join("work/out");
    // Unknown and finished ids, and a cancellation without an id, are ignored.
    s.ok("hf_lint", json!({}))?;
    for line in [cancel(json!(7)), cancel(json!("nope")), r#"{"jsonrpc":"2.0","method":"notifications/cancelled"}"#.into()] {
        s.send(line.as_bytes())?;
    }
    s.ok("hf_lint", json!({}))?;

    for id in [json!(1), json!("one")] {
        s.send(call(id.clone(), "hf_render_video", long_render("out/running.mp4")).as_bytes())?;
        std::thread::sleep(Duration::from_millis(15));
        s.send(call(json!("queued"), "hf_snapshot", json!({ "output_path": "out/queued.png" })).as_bytes())?;
        s.send(call(json!(2), "hf_lint", json!({})).as_bytes())?;
        s.send(cancel(json!("queued")).as_bytes())?;
        // The number and the string are different ids.
        s.send(cancel(json!("2")).as_bytes())?;
        s.send(cancel(id).as_bytes())?;
        assert_eq!(s.receive()?["id"], 2);
        assert!(!out.exists(), "a cancelled request wrote its output");
    }
    s.stop()
}

#[test]
fn a_burst_is_answered_in_order_until_the_end_of_input() -> Test {
    let mut s = Mcp::start("burst", &["--project", "."])?;
    let mut burst = call(json!(0), "hf_render_video", json!({ "output_path": "v.mp4", "end": 1, "scale": 0.25, "backend": "cpu" }));
    for id in 1..=300 {
        burst += "\n";
        burst += &call(json!(id), "hf_get_html", json!({}));
        if id % 3 == 0 {
            burst += "\n";
            burst += &cancel(json!(id));
        }
    }
    // The last line has no line break: input can end anywhere.
    s.stdin.write_all(burst.as_bytes())?;
    let Mcp { dir, mut child, stdin, stdout } = s;
    drop(stdin);
    let answers = stdout.lines().map(|l| Ok(serde_json::from_str(&l?)?)).collect::<Result<Vec<Value>, Box<dyn Error>>>()?;
    let ids: Vec<u64> = answers.iter().filter_map(|a| a["id"].as_u64()).collect();
    assert_eq!(ids, (0..=300).filter(|id| *id == 0 || id % 3 != 0).collect::<Vec<u64>>());
    assert!(answers.iter().all(|a| a["result"]["isError"] == false));
    assert!(child.wait()?.success());
    assert!(dir.join("work/v.mp4").exists());
    Ok(fs::remove_dir_all(dir)?)
}

#[test]
fn a_stub_bridge_never_passes_for_a_full_one() -> Test {
    let mut s = Mcp::start("stub", &["--project", "."])?;
    let unread = usize::from(!bridge_can_patch());
    let warned = |body: &Value| body["warnings"].as_array().is_some_and(|w| w.len() == unread);

    let still = s.ok("hf_render_video", json!({ "output_path": "a.png", "scale": 0.25 }))?;
    assert!(warned(&still), "{still}");
    let shot = s.ok("hf_snapshot", json!({ "max_side": 64 }))?;
    assert!(warned(&shot), "{shot}");
    for tool in ["render_preview", "render_frame"] {
        let result = s.tool(tool, json!({ "max_side": 64 }))?;
        assert_eq!(result["isError"], false, "{result}");
        let content = result["content"].as_array().ok_or("no content")?;
        let warnings = content.iter().filter(|c| c["text"].as_str().is_some_and(|t| t.starts_with("{\"warnings\""))).count();
        assert_eq!(warnings, unread, "{tool}");
    }

    let html = s.ok("hf_render_video", json!({ "output_path": "copy.html" }))?;
    assert_eq!(html["warnings"], json!([]));
    let lottie = [("o.json", Some("lottie"), &b"{"[..]), ("o.lottie", None, b"PK"), ("p.lottie", Some("lottie"), b"PK")];
    for (output, format, magic) in lottie {
        let mut args = json!({ "output_path": output });
        if let Some(format) = format {
            args["format"] = json!(format);
        }
        let path = s.dir.join("work").join(output);
        if bridge_can_patch() {
            s.ok("hf_render_video", args)?;
            assert!(fs::read(path)?.starts_with(magic), "{output}");
        } else {
            assert_eq!(s.fails("hf_render_video", args)?, "bridge-unavailable");
            assert!(!path.exists());
        }
    }
    for (output, format) in [("a.mp4", "gif"), ("a.json", "png"), ("a.lottie", "webm"), ("a.png", "lottie"), ("a.txt", "h264")] {
        let args = json!({ "output_path": output, "format": format });
        assert_eq!(s.fails("hf_render_video", args)?, "format-mismatch", "{output} {format}");
    }
    assert_eq!(s.fails("hf_render_video", json!({ "output_path": "a.json" }))?, "invalid-format");
    s.ok("hf_render_video", json!({ "output_path": "bare", "format": "jpeg", "scale": 0.25 }))?;

    fs::create_dir(s.dir.join("work/dir.png"))?;
    assert_eq!(s.fails("hf_render_video", json!({ "output_path": "dir.png", "scale": 0.1 }))?, "invalid-output");
    assert_eq!(s.fails("hf_snapshot", json!({ "output_path": "dir.png", "scale": 0.1 }))?, "invalid-output");
    s.stop()
}

#[test]
fn an_unreadable_project_says_what_to_do() -> Test {
    let mut s = Mcp::start("unreadable", &["--project", "."])?;
    let index = s.dir.join("work/index.html");
    let patch = json!({ "ops": [{ "op": "set_text", "element_id": "title", "text": "x" }] });
    assert_eq!(s.html()?, HTML);
    for content in [None, Some(&b""[..]), Some(b"\xff\xfe")] {
        fs::remove_file(&index)?;
        if let Some(content) = content {
            fs::write(&index, content)?;
        }
        for (tool, args) in [
            ("hf_get_html", json!({})),
            ("hf_patch_html", patch.clone()),
            ("hf_undo", json!({})),
            ("render_frame", json!({})),
            ("command_run", json!({ "command": "layer.list" })),
        ] {
            let result = s.tool(tool, args)?;
            assert_eq!(result["isError"], true, "{tool}: {result}");
            let body: Value = serde_json::from_str(result["content"][0]["text"].as_str().ok_or("no text")?)?;
            let hint = body["error"]["hint"].as_str().ok_or(format!("{tool}: no hint in {body}"))?;
            assert!(hint.contains(&index.display().to_string()) && hint.contains("hf_open_html"), "{tool}: {body}");
        }
        fs::write(&index, HTML)?;
        assert_eq!(s.html()?, HTML, "the project works again once its file is back");
    }
    s.stop()
}

#[test]
fn paths_are_confined() -> Test {
    let mut s = Mcp::start("confined", &[])?;
    let outside = s.dir.join("secret.html").display().to_string();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&s.dir, s.dir.join("work/link"))?;
    let mut open_paths = vec!["../secret.html", outside.as_str()];
    #[cfg(unix)]
    open_paths.push("link/secret.html");
    for path in open_paths {
        assert_eq!(s.fails("hf_open_html", json!({ "path": path }))?, "access-denied", "{path}");
    }
    s.ok("hf_open_html", json!({ "html": HTML }))?;
    let absolute = s.dir.join("x.png").display().to_string();
    let mut out_paths = vec!["../x.png", absolute.as_str()];
    #[cfg(unix)]
    out_paths.push("link/x.png");
    for path in out_paths {
        for tool in ["hf_snapshot", "hf_render_video", "render_preview", "render_frame"] {
            assert_eq!(s.fails(tool, json!({ "output_path": path }))?, "access-denied", "{tool} {path}");
        }
        let save = json!({ "command": "file.saveAs", "params": { "path": path } });
        assert_eq!(s.fails("command_run", save)?, "access-denied", "{path}");
    }
    assert!(!s.dir.join("x.png").exists());
    if bridge_can_patch() {
        let html = HTML.replace("</h1>", "</h1><img id=\"i\" class=\"clip\" data-start=\"0\" data-duration=\"1\" data-track-index=\"1\" src=\"../x.png\">");
        assert_eq!(s.fails("hf_open_html", json!({ "html": html }))?, "access-denied");
    }
    s.stop()
}
