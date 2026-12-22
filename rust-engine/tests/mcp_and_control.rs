//! Integration test suite for the RattleFX stdio MCP JSON-RPC 2.0 server and
//! authenticated loopback (`127.0.0.1`) TCP JSON-lines control server.

use std::fs;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rattlefx_engine::control::{compute_auth_proof, start_control_server};
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::mcp::{ERR_INVALID_PARAMS, ERR_PARSE, McpServer, PROTOCOL_VERSION};
use rattlefx_engine::session::StudioSession;
use rattlefx_engine::showcase::ShowcaseKind;
use serde_json::{Value, json};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn fresh_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rfx_mcp_ctrl_{tag}_{}_{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    fs::canonicalize(dir).unwrap()
}

/// Minimal pure-Rust base64 decoder for validating inline PNG responses from MCP & Control channel.
fn base64_decode(input: &str) -> Vec<u8> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        let a = val(chunk[0]).unwrap_or(0) as u32;
        let b = val(chunk[1]).unwrap_or(0) as u32;
        out.push(((a << 2) | (b >> 4)) as u8);
        if chunk.len() > 2 && chunk[2] != b'=' {
            let c = val(chunk[2]).unwrap_or(0) as u32;
            out.push((((b & 0xf) << 4) | (c >> 2)) as u8);
            if chunk.len() > 3 && chunk[3] != b'=' {
                let d = val(chunk[3]).unwrap_or(0) as u32;
                out.push((((c & 0x3) << 6) | d) as u8);
            }
        }
    }
    out
}

fn call_mcp(srv: &mut McpServer, req: Value) -> Value {
    let line = req.to_string();
    let resp = srv.handle_line(&line).expect("Expected JSON-RPC response");
    serde_json::from_str(&resp).expect("Response must be valid JSON")
}

#[test]
fn mcp_stdio_lifecycle_tools_resources_atomic_batch_and_previews() {
    let tmp = fresh_temp_dir("mcp_full");
    let mut session = StudioSession::with_showcase(ShowcaseKind::AnimatedTitle);
    session.resolution_scale = 0.15;
    let mut srv = McpServer::new(session);

    // 1. initialize
    let init = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "qa-e2e-tests", "version": "1.0" }
            }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
    assert!(srv.initialized);

    // notifications/initialized returns None
    assert!(
        srv.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none()
    );

    // 2. ping
    let ping = call_mcp(&mut srv, json!({ "jsonrpc": "2.0", "id": 2, "method": "ping", "params": {} }));
    assert!(ping["error"].is_null());
    assert!(ping["result"].is_object());

    // 3. tools/list
    let tools = call_mcp(&mut srv, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {} }));
    let tool_names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for required in [
        "command_list",
        "command_run",
        "command_batch",
        "batch",
        "doc_inspect",
        "render_preview",
        "list_effects",
        "agent_folders",
    ] {
        assert!(tool_names.contains(&required), "Missing MCP tool '{required}'");
    }

    // 4. resources/list & resources/read
    let res_list = call_mcp(&mut srv, json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list", "params": {} }));
    assert!(res_list["result"]["resources"].as_array().unwrap().len() >= 4);

    for uri in ["rattlefx://document", "rattlefx://commands", "effectcraft://document"] {
        let rr = call_mcp(
            &mut srv,
            json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": { "uri": uri } }),
        );
        let text = rr["result"]["contents"][0]["text"].as_str().unwrap();
        let _: Value = serde_json::from_str(text).expect("Resource text must be valid JSON");
    }

    // 5. command_list & list_effects & agent_folders
    let cl = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "command_list", "arguments": { "filter": "layer", "limit": 20 } }
        }),
    );
    assert_eq!(cl["result"]["isError"], false);
    let cl_json: Value = serde_json::from_str(cl["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(cl_json["total"].as_u64().unwrap() >= 450);
    assert!(cl_json["count"].as_u64().unwrap() > 0);

    let le = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": { "name": "list_effects", "arguments": { "category": "Blur" } }
        }),
    );
    let le_json: Value = serde_json::from_str(le["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(le_json["total"], 308);
    assert!(le_json["count"].as_u64().unwrap() >= 10);

    let af = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "agent_folders", "arguments": {} }
        }),
    );
    let af_json: Value = serde_json::from_str(af["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(af_json["confined"], false);

    // 6. command_run
    let before_layers = srv.session.active_comp().unwrap().layers.len();
    let cr = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "command_run",
                "arguments": {
                    "command": "layer.newSolid",
                    "params": { "name": "MCP Accent", "width": 640, "height": 360 }
                }
            }
        }),
    );
    assert_eq!(cr["result"]["isError"], false);
    assert_eq!(srv.session.active_comp().unwrap().layers.len(), before_layers + 1);

    // 7. command_batch & atomic batch rollback + atomic single-undo grouping
    let layers_before_rollback = srv.session.active_comp().unwrap().layers.len();
    let bad_batch = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "batch",
                "arguments": {
                    "atomic": true,
                    "commands": [
                        { "command": "layer.newSolid", "params": { "name": "Will Rollback" } },
                        { "command": "nonexistent.command.xyz", "params": {} }
                    ]
                }
            }
        }),
    );
    assert_eq!(bad_batch["result"]["isError"], true);
    let bb_json: Value = serde_json::from_str(bad_batch["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(bb_json["rolledBack"], true);
    assert_eq!(
        srv.session.active_comp().unwrap().layers.len(),
        layers_before_rollback,
        "Atomic batch failure must roll back earlier edits"
    );

    // Successful atomic batch coalesces into ONE undo step
    let ok_batch = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "command_batch",
                "arguments": {
                    "atomic": true,
                    "commands": [
                        { "command": "layer.newNull", "params": { "name": "Batch Null 1" } },
                        { "command": "layer.newNull", "params": { "name": "Batch Null 2" } }
                    ]
                }
            }
        }),
    );
    assert_eq!(ok_batch["result"]["isError"], false);
    assert_eq!(srv.session.active_comp().unwrap().layers.len(), layers_before_rollback + 2);
    srv.session.undo().expect("undo atomic batch");
    assert_eq!(
        srv.session.active_comp().unwrap().layers.len(),
        layers_before_rollback,
        "One undo must revert the entire atomic batch"
    );

    // 8. doc_inspect
    let di = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": { "name": "doc_inspect", "arguments": { "layer": 1, "depth": 2 } }
        }),
    );
    assert_eq!(di["result"]["isError"], false);
    let di_json: Value = serde_json::from_str(di["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(di_json["summary"]["activeComp"].is_object());
    assert!(di_json["layerTree"].is_object());

    // 9. render_preview: single PNG + multi-time contact sheet PNG
    let single_path = tmp.join("preview_single.png");
    let rp_single = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "render_preview",
                "arguments": {
                    "time": 1.35,
                    "max_side": 160,
                    "output_path": single_path.display().to_string()
                }
            }
        }),
    );
    assert_eq!(rp_single["result"]["isError"], false);
    let single_b64 = rp_single["result"]["content"][0]["data"].as_str().unwrap();
    let single_png = base64_decode(single_b64);
    assert_eq!(&single_png[0..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(fs::read(&single_path).unwrap(), single_png);

    let sheet_path = tmp.join("preview_sheet.png");
    let rp_sheet = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "render_preview",
                "arguments": {
                    "times": [0.2, 1.35, 3.0],
                    "columns": 3,
                    "max_side": 240,
                    "output_path": sheet_path.display().to_string()
                }
            }
        }),
    );
    assert_eq!(rp_sheet["result"]["isError"], false);
    let sheet_b64 = rp_sheet["result"]["content"][0]["data"].as_str().unwrap();
    let sheet_png = base64_decode(sheet_b64);
    assert_eq!(&sheet_png[0..8], b"\x89PNG\r\n\x1a\n");
    let sheet_meta: Value =
        serde_json::from_str(rp_sheet["result"]["content"][1]["text"].as_str().unwrap()).unwrap();
    assert_eq!(sheet_meta["mode"], "contact_sheet");
    assert_eq!(sheet_meta["columns"], 3);
    assert_eq!(sheet_meta["rows"], 1);
    assert_eq!(fs::read(&sheet_path).unwrap(), sheet_png);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_rejects_unknown_keys_recovers_from_malformed_json_and_enforces_io_confinement() {
    let base = fresh_temp_dir("mcp_confined");
    let read_dir = base.join("read_root");
    let write_dir = base.join("write_root");
    let outside_dir = base.join("outside_secret");
    fs::create_dir_all(&read_dir).unwrap();
    fs::create_dir_all(&write_dir).unwrap();
    fs::create_dir_all(&outside_dir).unwrap();

    let secret_file = outside_dir.join("secret.ecproj");
    fs::write(&secret_file, b"{}").unwrap();

    let io = IoPolicy::confined(&read_dir, &write_dir).expect("IoPolicy::confined");
    let session = StudioSession::with_io(io);
    let mut srv = McpServer::new(session);

    // 1. Stream test: malformed JSON (-32700) followed by valid ping + unknown key (-32602)
    let input_stream = concat!(
        "{broken json line!!!\n",
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"agent_folders\",\"arguments\":{\"unexpectedKey\":123}}}\n"
    );
    let mut output_buf = Vec::new();
    srv.run_io(Cursor::new(input_stream.as_bytes()), &mut output_buf)
        .expect("run_io must recover cleanly from malformed JSON");

    let lines: Vec<Value> = String::from_utf8(output_buf)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["error"]["code"], ERR_PARSE);
    assert!(lines[1]["error"].is_null());
    assert_eq!(lines[1]["id"], 1);
    assert_eq!(lines[2]["error"]["code"], ERR_INVALID_PARAMS);

    // 2. Confined agent_folders reports roots
    let af = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "agent_folders", "arguments": {} }
        }),
    );
    let af_json: Value = serde_json::from_str(af["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(af_json["confined"], true);
    assert_eq!(af_json["readRoots"][0], read_dir.display().to_string());
    assert_eq!(af_json["writeRoots"][0], write_dir.display().to_string());

    // 3. Block read outside read_root
    let blocked_read = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "command_run",
                "arguments": {
                    "command": "file.open",
                    "params": { "path": secret_file.display().to_string() }
                }
            }
        }),
    );
    assert_eq!(blocked_read["result"]["isError"], true, "Must block read outside read_root");

    // 4. Block write outside write_root
    let blocked_write_path = outside_dir.join("escape.png");
    let blocked_write = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "render_preview",
                "arguments": {
                    "time": 0.0,
                    "max_side": 64,
                    "output_path": blocked_write_path.display().to_string()
                }
            }
        }),
    );
    assert_eq!(blocked_write["result"]["isError"], true, "Must block write outside write_root");
    assert!(!blocked_write_path.exists());

    // 5. Allow write inside write_root
    let allowed_write_path = write_dir.join("ok_preview.png");
    let allowed_write = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "render_preview",
                "arguments": {
                    "time": 0.0,
                    "max_side": 64,
                    "output_path": allowed_write_path.display().to_string()
                }
            }
        }),
    );
    assert_eq!(allowed_write["result"]["isError"], false);
    assert!(allowed_write_path.exists());

    // 6. Block run_script while confined
    let blocked_script = call_mcp(
        &mut srv,
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "run_script",
                "arguments": { "code": "1 + 1;" }
            }
        }),
    );
    assert_eq!(blocked_script["result"]["isError"], true, "Must block run_script while confined");

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn tcp_control_server_auth_handshake_smuggling_defense_and_rpc_commands() {
    let tmp = fresh_temp_dir("tcp_ctrl");
    let token_dir = tmp.join("secure_run");
    let token_path = token_dir.join("control.token");

    let session = Arc::new(Mutex::new(StudioSession::with_showcase(ShowcaseKind::LottieBadge)));
    let mut srv = start_control_server(session, 0, Some(token_path.clone()))
        .expect("start_control_server failed");

    assert_eq!(srv.addr.ip().to_string(), "127.0.0.1");
    assert!(srv.addr.port() > 0);
    assert_eq!(srv.token.len(), 64);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&token_dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&token_path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // 1. HTTP smuggling rejection (GET & POST)
    for http_probe in [
        b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".as_slice(),
        b"POST /rpc HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{}".as_slice(),
    ] {
        let mut s = TcpStream::connect(srv.addr).expect("connect for smuggling test");
        s.write_all(http_probe).unwrap();
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["ok"], false, "HTTP smuggling must be rejected");
    }

    // 2. Unauthenticated rejection -> invalid proof rejection -> valid HMAC-SHA256 handshake -> commands
    {
        let s = TcpStream::connect(srv.addr).expect("connect control client");
        let mut w = s.try_clone().unwrap();
        let mut r = BufReader::new(s);
        let mut send = |req: Value| -> Value {
            let mut txt = req.to_string();
            txt.push('\n');
            w.write_all(txt.as_bytes()).unwrap();
            w.flush().unwrap();
            let mut resp = String::new();
            r.read_line(&mut resp).unwrap();
            serde_json::from_str(resp.trim()).expect("Control response must be JSON")
        };

        // Unauthenticated request rejected
        let unauth = send(json!({ "id": 1, "method": "engine.commands", "params": {} }));
        assert_eq!(unauth["ok"], false);

        // Request challenge nonce
        let ch = send(json!({ "id": 2, "method": "auth.challenge", "params": {} }));
        assert_eq!(ch["ok"], true);
        assert_eq!(ch["result"]["algorithm"], "HMAC-SHA256");
        let nonce = ch["result"]["nonce"].as_str().unwrap().to_string();

        // Wrong HMAC proof rejected
        let bad_auth = send(json!({ "id": 3, "method": "auth", "params": { "proof": "0000deadbeef" } }));
        assert_eq!(bad_auth["ok"], false);

        // Valid HMAC-SHA256 proof accepted
        let proof = compute_auth_proof(&srv.token, &nonce);
        let good_auth = send(json!({ "id": 4, "method": "auth", "params": { "proof": proof } }));
        assert_eq!(good_auth["ok"], true);
        assert_eq!(good_auth["result"]["authenticated"], true);

        // engine.commands
        let cmds = send(json!({ "id": 5, "method": "engine.commands", "params": {} }));
        assert_eq!(cmds["ok"], true);
        assert!(cmds["result"]["count"].as_u64().unwrap() >= 450);

        // engine.execute
        let exec = send(json!({
            "id": 6,
            "method": "engine.execute",
            "params": {
                "command": "layer.newSolid",
                "params": { "name": "TCP Control Solid", "width": 256, "height": 256 }
            }
        }));
        assert_eq!(exec["ok"], true);

        let sum = send(json!({
            "id": 7,
            "method": "engine.execute",
            "params": { "command": "project.summary", "params": {} }
        }));
        assert_eq!(sum["ok"], true);
        assert!(
            sum["result"]["activeComp"]["layers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["name"] == "TCP Control Solid")
        );

        // render.frame
        let rf = send(json!({
            "id": 8,
            "method": "render.frame",
            "params": { "time": 1.2, "maxSide": 96 }
        }));
        assert_eq!(rf["ok"], true);
        let png = base64_decode(rf["result"]["pngBase64"].as_str().unwrap());
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");
    }

    srv.shutdown();
    let _ = fs::remove_dir_all(&tmp);
}
