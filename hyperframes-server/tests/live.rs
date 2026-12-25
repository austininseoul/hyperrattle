//! Drives a real server on a free port with real HTTP and WebSocket clients.

use std::error::Error;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use hyperframes_server::client::notify_reload;
use hyperframes_server::http::{ServeConfig, Server};
use hyperframes_server::store::bridge_can_patch;
use serde_json::{Value, json};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

type Res<T = ()> = Result<T, Box<dyn Error>>;

fn page(text: &str) -> String {
    format!(
        "<!doctype html><html><body><div id=\"root\" data-composition-id=\"main\" data-start=\"0\" data-width=\"64\" \
         data-height=\"64\" data-duration=\"2\" data-fps=\"10\"><h1 id=\"title\" class=\"clip\" data-start=\"0\" \
         data-duration=\"2\" data-track-index=\"0\">{text}</h1></div></body></html>"
    )
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Res<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("hf-live-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(dir.join("project/assets"))?;
        Ok(Self(fs::canonicalize(dir)?))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Studio {
    dir: TempDir,
    addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl Studio {
    fn start(with_bundle: bool) -> Res<Self> {
        let dir = TempDir::new()?;
        fs::write(dir.0.join("project/index.html"), page("one"))?;
        fs::write(dir.0.join("secret.txt"), "secret")?;
        let studio_dir = with_bundle.then(|| dir.0.join("studio"));
        if let Some(studio) = &studio_dir {
            fs::create_dir_all(studio.join("pkg"))?;
            fs::write(studio.join("index.html"), "<p>bundle</p>")?;
            fs::write(studio.join("pkg/app.wasm"), b"\0asm")?;
        }
        let config = ServeConfig { project: dir.0.join("project"), host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: 0, studio_dir };
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let (ready, bound) = mpsc::channel();
        let thread = thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            runtime.block_on(async {
                let server = Server::bind(config).await.map_err(|e| e.to_string())?;
                ready.send(server.addr()).map_err(|e| e.to_string())?;
                let shutdown = async {
                    let _ = stopped.await;
                };
                server.run(shutdown).await.map_err(|e| e.to_string())
            })
        });
        let addr = bound.recv_timeout(Duration::from_secs(20))?;
        Ok(Self { dir, addr, stop: Some(stop), thread: Some(thread) })
    }

    fn html_path(&self) -> PathBuf {
        self.dir.0.join("project/index.html")
    }

    fn assets(&self) -> PathBuf {
        self.dir.0.join("project/assets")
    }

    fn ws_url(&self) -> String {
        format!("ws://{}/ws", self.addr)
    }

    fn raw(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Res<Response> {
        let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        if !headers.iter().any(|(k, _)| *k == "Host") {
            head += &format!("Host: {}\r\n", self.addr);
        }
        for (k, v) in headers {
            head += &format!("{k}: {v}\r\n");
        }
        let mut stream = TcpStream::connect(self.addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(20)))?;
        stream.write_all(format!("{head}\r\n").as_bytes())?;
        stream.write_all(body)?;
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply)?;
        let split = reply.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no header end")?;
        let head = String::from_utf8(reply[..split].to_vec())?.to_ascii_lowercase();
        let status = head.split(' ').nth(1).ok_or("no status")?.parse()?;
        Ok(Response { status, head, body: reply[split + 4..].to_vec() })
    }

    fn get(&self, path: &str) -> Res<Response> {
        self.raw("GET", path, &[], b"")
    }

    fn post(&self, path: &str, body: &Value) -> Res<Response> {
        self.raw("POST", path, &[("Content-Type", "application/json")], body.to_string().as_bytes())
    }

    fn connect(&self) -> Res<(Socket, Value)> {
        let stream = TcpStream::connect(self.addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let (socket, _) = tungstenite::client(self.ws_url(), stream).map_err(|e| e.to_string())?;
        let mut socket = Socket(socket);
        let hello = socket.next()?;
        assert_eq!(hello["type"], "hello");
        Ok((socket, hello))
    }

    fn stop(&mut self) -> Res<Duration> {
        let started = Instant::now();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| "server thread failed")??;
        }
        Ok(started.elapsed())
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Response {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Response {
    fn json(&self) -> Res<Value> {
        Ok(serde_json::from_slice(&self.body)?)
    }

    fn has(&self, header: &str) -> bool {
        self.head.lines().any(|l| l == header)
    }

    fn refused(&self, status: u16, code: &str) -> Res {
        let body = self.json()?;
        assert_eq!((self.status, &body["ok"], &body["error"]["code"]), (status, &json!(false), &json!(code)), "{body}");
        Ok(())
    }
}

struct Socket(WebSocket<TcpStream>);

impl Socket {
    fn next(&mut self) -> Res<Value> {
        loop {
            if let Message::Text(text) = self.0.read()? {
                return Ok(serde_json::from_str(&text)?);
            }
        }
    }

    fn wait(&mut self, kind: &str) -> Res<Value> {
        loop {
            let message = self.next()?;
            if message["type"] == kind {
                return Ok(message);
            }
        }
    }

    fn send(&mut self, message: &Value) -> Res {
        Ok(self.0.send(Message::text(message.to_string()))?)
    }
}

fn replace_file(path: &Path, content: &str) -> Res {
    let temp = path.with_extension("swp");
    fs::write(&temp, content)?;
    Ok(fs::rename(temp, path)?)
}

#[test]
fn http_api() -> Res {
    let studio = Studio::start(false)?;
    let health = studio.get("/api/health")?.json()?;
    assert_eq!((&health["ok"], &health["revision"]), (&json!(true), &json!(1)));

    let project = studio.get("/api/project")?.json()?;
    assert_eq!(project["path"], json!(studio.html_path()));
    for key in ["info", "timeline", "document"] {
        assert!(project[key].is_object(), "{key}");
    }
    assert_eq!((&project["frameMd"], &project["canUndo"]), (&Value::Null, &json!(false)));
    let lint = studio.get("/api/lint")?.json()?;
    assert!(lint["ok"] == true && lint["errorCount"].is_u64(), "{lint}");

    assert_eq!(studio.get("/api/html")?.json()?["html"], page("one"));
    let raw = studio.raw("GET", "/api/html", &[("Accept", "text/html,application/xml;q=0.9,*/*;q=0.8")], b"")?;
    assert_eq!(raw.body, page("one").as_bytes());

    // A new document, undo, redo: the file on disk follows.
    let change = studio.post("/api/html", &json!({ "html": page("two") }))?.json()?;
    assert_eq!((&change["ok"], &change["htmlChanged"], &change["revision"]), (&json!(true), &json!(true), &json!(2)));
    assert_eq!(fs::read_to_string(studio.html_path())?, page("two"));
    assert_eq!(studio.raw("POST", "/api/undo", &[], b"")?.json()?["revision"], 3);
    assert_eq!(fs::read_to_string(studio.html_path())?, page("one"));
    studio.post("/api/undo", &json!({}))?.refused(409, "nothing-to-undo")?;
    assert_eq!(studio.post("/api/redo", &json!({}))?.json()?["revision"], 4);
    assert_eq!(fs::read_to_string(studio.html_path())?, page("two"));

    let op = json!({ "op": "set_text", "element_id": "title", "text": "Patched" });
    for body in [json!({ "ops": [op] }), json!([op]), op.clone()] {
        let reply = studio.post("/api/patch", &body)?;
        if bridge_can_patch() {
            assert_eq!(reply.status, 200);
            assert!(fs::read_to_string(studio.html_path())?.contains("Patched"));
        } else {
            reply.refused(501, "bridge-unavailable")?;
        }
    }
    studio.post("/api/patch", &json!({ "op": "explode" }))?.refused(400, "invalid-patch")?;
    studio.post("/api/command", &json!({ "command": "file.new" }))?.refused(400, "command-refused")?;
    let undone = studio.post("/api/command", &json!({ "command": "edit.undo" }))?.json()?;
    assert!(undone["changed"] == true && undone["result"].is_null(), "{undone}");

    assert!(studio.get("/api/effects?search=glow")?.json()?["count"].as_u64() > Some(0));
    assert!(studio.get("/api/effects?presets=true")?.json()?["presets"].is_array());
    assert!(studio.get("/api/commands?search=undo")?.json()?["count"].as_u64() > Some(0));

    let frame = studio.get("/api/frame?t=0.5&scale=0.25")?;
    assert!(frame.body.starts_with(b"\x89PNG") && frame.head.contains("x-render-ms: ") && frame.head.contains("x-revision: "));
    let jpeg = studio.get("/api/frame?scale=0.25&quality=draft&format=jpeg")?;
    assert!(jpeg.has("content-type: image/jpeg") && jpeg.body.starts_with(b"\xff\xd8"));
    studio.get("/api/frame?t=99")?.refused(400, "invalid-time")?;
    studio.get("/api/frame?t=soon")?.refused(400, "invalid-query")?;

    studio.raw("POST", "/api/html", &[("Content-Type", "text/plain")], b"{}")?.refused(415, "unsupported-media-type")?;
    studio.raw("POST", "/api/html", &[("Content-Type", "application/json")], b"{")?.refused(400, "invalid-json")?;
    studio.get("/api/nope")?.refused(404, "not-found")?;
    studio.get("/api/undo")?.refused(405, "method-not-allowed")?;

    // The limit leaves room for a real document.
    let large = page(&"x".repeat(5 << 20));
    assert_eq!(studio.post("/api/html", &json!({ "html": large }))?.status, 200);

    let status = studio.get("/")?;
    let text = String::from_utf8(status.body)?;
    assert!(text.contains(&studio.html_path().display().to_string()) && text.contains("/api/frame"));
    Ok(())
}

#[test]
fn export_stays_in_the_project() -> Res {
    let studio = Studio::start(false)?;
    let done = studio.post("/api/export", &json!({ "format": "png", "scale": 0.25, "output": "out/still.png" }))?.json()?;
    let file = studio.dir.0.join("project/out/still.png");
    assert_eq!((&done["output"], &done["bytes"]), (&json!(file), &json!(fs::metadata(&file)?.len())));
    assert!(done["timings"]["total_ms"].is_f64() && done["format"] == "png", "{done}");

    let bytes = studio.post("/api/export", &json!({ "format": "gif", "scale": 0.1, "end": 0.2 }))?;
    assert!(bytes.has("content-type: image/gif") && bytes.body.starts_with(b"GIF8"));

    #[cfg(unix)]
    std::os::unix::fs::symlink(&studio.dir.0, studio.dir.0.join("project/link"))?;
    let mut bad_outputs = vec!["../escaped.png".to_string(), studio.dir.0.join("escaped.png").display().to_string()];
    #[cfg(unix)]
    bad_outputs.push("link/escaped.png".into());
    for output in bad_outputs {
        studio.post("/api/export", &json!({ "format": "png", "output": output }))?.refused(403, "access-denied")?;
    }
    assert!(!studio.dir.0.join("escaped.png").exists());
    studio.post("/api/export", &json!({ "format": "png", "output": "index.html" }))?.refused(400, "invalid-output")?;
    assert_eq!(fs::read_to_string(studio.html_path())?, page("one"));
    Ok(())
}

#[test]
fn every_client_sees_every_change() -> Res {
    let mut studio = Studio::start(false)?;
    let (mut a, hello) = studio.connect()?;
    let (mut b, _) = studio.connect()?;
    assert!(hello["html"] == page("one") && hello["document"].is_object() && hello["canUndo"] == false);

    a.send(&json!({ "type": "set_html", "id": 7, "html": page("two") }))?;
    let ack = a.wait("ack")?;
    assert_eq!((&ack["id"], &ack["revision"], &ack["htmlChanged"]), (&json!(7), &json!(2), &json!(true)));
    let event = b.next()?;
    assert_eq!((&event["type"], &event["origin"], &event["html"]), (&json!("html"), &json!("browser"), &json!(page("two"))));
    assert_eq!((&event["changed"], &event["canUndo"], &event["canRedo"]), (&json!(true), &json!(true), &json!(false)));
    assert_eq!(fs::read_to_string(studio.html_path())?, page("two"));

    // The next event is the external edit: the server's own write did not come back as one.
    thread::sleep(Duration::from_millis(500));
    replace_file(&studio.html_path(), &page("three"))?;
    for socket in [&mut a, &mut b] {
        let mut event = socket.next()?;
        if event["revision"] == 2 {
            event = socket.next()?;
        }
        assert_eq!((&event["origin"], &event["revision"], &event["html"]), (&json!("disk"), &json!(3), &json!(page("three"))));
    }

    studio.post("/api/undo", &json!({}))?;
    b.send(&json!({ "type": "redo" }))?;
    for origin in ["api", "browser"] {
        let (x, y) = (a.wait("html")?, b.wait("html")?);
        assert_eq!((&x["origin"], &x["revision"]), (&json!(origin), &y["revision"]));
    }
    b.wait("ack")?;

    // A disk edit that an API call finds first is still announced, also when the call fails.
    replace_file(&studio.html_path(), &page("four"))?;
    studio.post("/api/patch", &json!([{ "op": "set_text", "element_id": "missing", "text": "x" }]))?;
    let event = a.wait("html")?;
    assert_eq!((&event["origin"], &event["html"]), (&json!("disk"), &json!(page("four"))));

    a.send(&json!({ "type": "ping", "id": "p" }))?;
    assert_eq!(a.wait("pong")?["id"], "p");
    a.send(&json!({ "type": "frame", "id": 1, "t": 0.5, "scale": 0.25 }))?;
    let frame = a.wait("frame")?;
    assert!(frame["mime"] == "image/jpeg" && frame["data"].as_str().is_some_and(|d| d.starts_with("/9j/")));
    a.send(&json!({ "type": "nonsense", "id": 2 }))?;
    let error = a.wait("error")?;
    assert_eq!((&error["id"], &error["error"]["code"]), (&json!(2), &json!("invalid-message")));

    assert!(studio.stop()? < Duration::from_secs(2), "open WebSockets delay the shutdown");
    Ok(())
}

#[test]
fn a_bad_file_is_reported_once_and_the_last_good_state_stays() -> Res {
    let studio = Studio::start(false)?;
    let (mut client, _) = studio.connect()?;
    replace_file(&studio.html_path(), " ")?;
    let error = client.next()?;
    assert_eq!((&error["type"], &error["error"]["code"]), (&json!("error"), &json!("empty-html")));
    assert_eq!(studio.get("/api/html")?.json()?["html"], page("one"));
    fs::remove_file(studio.html_path())?;
    assert_eq!(client.next()?["error"]["code"], "io-error");
    thread::sleep(Duration::from_millis(600));
    fs::write(studio.html_path(), page("back"))?;
    let event = client.next()?;
    assert_eq!((&event["type"], &event["html"]), (&json!("html"), &json!(page("back"))));
    Ok(())
}

#[test]
fn a_slow_client_ends_with_the_current_state() -> Res {
    let studio = Studio::start(false)?;
    let (mut slow, _) = studio.connect()?;
    let filler = "x".repeat(1 << 20);
    for i in 0..40 {
        assert_eq!(studio.post("/api/html", &json!({ "html": page(&format!("{i} {filler}")) }))?.status, 200);
    }
    let mut last = 1;
    let mut received = 0;
    while last < 41 {
        let event = slow.wait("html")?;
        let revision = event["revision"].as_u64().ok_or("no revision")?;
        assert!(revision > last, "{revision} after {last}");
        last = revision;
        received += 1;
    }
    assert!(received < 40, "the queue never overflowed, so this test shows nothing");
    Ok(())
}

#[test]
fn notify_reload_reaches_only_the_right_project() -> Res {
    let studio = Studio::start(false)?;
    let (mut client, _) = studio.connect()?;
    replace_file(&studio.html_path(), &page("cli"))?;
    assert_eq!(notify_reload(&studio.ws_url(), &studio.dir.0.join("project"))?, 2);
    assert_eq!(client.next()?["html"], page("cli"));

    let other = studio.dir.0.join("other.html");
    fs::write(&other, page("other"))?;
    let code = |url: &str, path: &Path| notify_reload(url, path).err().map(|e| e.code);
    assert_eq!(code(&studio.ws_url(), &other).as_deref(), Some("wrong-project"));
    assert_eq!(code("wss://127.0.0.1:1/ws", &other).as_deref(), Some("invalid-studio-url"));
    assert_eq!(code("ws://127.0.0.1:1/ws", &other).as_deref(), Some("studio-unreachable"));
    Ok(())
}

#[test]
fn foreign_hosts_and_origins_are_refused() -> Res {
    let studio = Studio::start(false)?;
    let own = format!("http://{}", studio.addr);
    let localhost = format!("localhost:{}", studio.addr.port());
    assert_eq!(studio.raw("GET", "/api/health", &[("Origin", &own)], b"")?.status, 200);
    assert_eq!(studio.raw("GET", "/api/health", &[("Host", &localhost)], b"")?.status, 200);
    let wrong_port = "http://127.0.0.1:1";
    for headers in [[("Host", "evil.example")], [("Origin", "http://evil.example")], [("Origin", "null")], [("Origin", wrong_port)]] {
        for path in ["/api/health", "/", "/assets/x"] {
            studio.raw("GET", path, &headers, b"")?.refused(403, "origin-refused")?;
        }
    }
    for (name, value, accepted) in [("origin", own.as_str(), true), ("origin", "http://evil.example", false), ("host", "evil.example", false)] {
        let mut request = studio.ws_url().into_client_request()?;
        request.headers_mut().insert(name, value.parse()?);
        let result = tungstenite::client(request, TcpStream::connect(studio.addr)?);
        assert_eq!(result.is_ok(), accepted, "{name}: {value}");
    }
    Ok(())
}

#[test]
fn static_files_stay_inside_their_roots() -> Res {
    let studio = Studio::start(true)?;
    fs::write(studio.assets().join("my clip.mp4"), "0123456789")?;
    fs::create_dir(studio.assets().join("dir"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(studio.dir.0.join("secret.txt"), studio.assets().join("link.txt"))?;

    assert_eq!(studio.get("/")?.body, b"<p>bundle</p>");
    assert!(studio.get("/pkg/app.wasm")?.has("content-type: application/wasm"));
    let whole = studio.get("/assets/my%20clip.mp4")?;
    assert!(whole.has("content-type: video/mp4") && whole.body == b"0123456789");

    for (range, status, content_range, body) in [
        ("bytes=2-4", 206, "content-range: bytes 2-4/10", "234"),
        ("bytes=7-", 206, "content-range: bytes 7-9/10", "789"),
        ("bytes=-2", 206, "content-range: bytes 8-9/10", "89"),
        ("bytes=10-", 416, "content-range: bytes */10", ""),
        ("bytes=0-1,4-5", 200, "content-length: 10", "0123456789"),
    ] {
        let reply = studio.raw("GET", "/assets/my%20clip.mp4", &[("Range", range)], b"")?;
        assert_eq!((reply.status, reply.body.as_slice()), (status, body.as_bytes()), "{range}");
        assert!(reply.has(content_range), "{range}: {}", reply.head);
    }

    let absolute = format!("/{}", studio.dir.0.join("secret.txt").display());
    for path in [
        "/assets/../index.html",
        "/assets/../../secret.txt",
        "/assets/%2e%2e/%2e%2e/secret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "/assets/%252e%252e/secret.txt",
        "/assets/..%5c..%5csecret.txt",
        "/assets/link.txt",
        "/assets/dir",
        "/assets/",
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/pkg",
        &absolute,
        &absolute.replacen("//", "/%2f", 1),
        &format!("/assets{absolute}"),
    ] {
        studio.get(path)?.refused(404, "not-found")?;
    }
    Ok(())
}

#[test]
fn each_revision_carries_its_own_origin() -> Res {
    let studio = Studio::start(false)?;
    let (mut client, _) = studio.connect()?;
    for i in 0..10u64 {
        let (disk, api) = (page(&format!("disk {i}")), page(&format!("api {i}")));
        replace_file(&studio.html_path(), &disk)?;
        studio.post("/api/html", &json!({ "html": api }))?;
        for (offset, origin, html) in [(2, "disk", disk), (3, "api", api)] {
            let event = client.wait("html")?;
            assert_eq!((&event["revision"], &event["origin"], &event["html"]), (&json!(2 * i + offset), &json!(origin), &json!(html)));
        }
    }
    Ok(())
}

#[test]
fn own_requests_are_answered_during_a_burst() -> Res {
    let studio = Studio::start(false)?;
    let (mut client, _) = studio.connect()?;
    let done = std::sync::atomic::AtomicBool::new(false);
    let filler = "x".repeat(50_000);
    thread::scope(|scope| -> Res {
        for writer in 0..3 {
            let (studio, done, filler) = (&studio, &done, &filler);
            scope.spawn(move || {
                let mut i = 0;
                while !done.load(Ordering::Relaxed) {
                    let _ = studio.post("/api/html", &json!({ "html": page(&format!("{writer} {i} {filler}")) }));
                    i += 1;
                }
            });
        }
        let mut talk = || -> Res {
            let mut seen = 0;
            for (request, reply) in [("ping", "pong"), ("undo", "ack"), ("frame", "frame")] {
                client.send(&json!({ "type": request, "scale": 0.1 }))?;
                let started = Instant::now();
                loop {
                    thread::sleep(Duration::from_millis(5));
                    let message = client.next()?;
                    assert!(started.elapsed() < Duration::from_secs(8), "no {reply}");
                    let revision = message["revision"].as_u64().unwrap_or(seen);
                    if message["type"] == "html" {
                        assert!(revision > seen, "{revision} after {seen}");
                        seen = revision;
                    } else if message["type"] == reply {
                        assert!(revision <= seen.max(1), "{reply} {revision} came before its change; at {seen}");
                        break;
                    }
                }
            }
            Ok(())
        };
        let result = talk();
        done.store(true, Ordering::Relaxed);
        result
    })
}

#[cfg(unix)]
#[test]
fn a_replacement_with_the_same_time_and_size_is_seen() -> Res {
    let studio = Studio::start(false)?;
    let (mut client, _) = studio.connect()?;
    thread::sleep(Duration::from_millis(500));
    let next = studio.dir.0.join("project/next");
    fs::write(&next, page("two"))?;
    fs::File::options().write(true).open(&next)?.set_modified(fs::metadata(studio.html_path())?.modified()?)?;
    fs::rename(next, studio.html_path())?;
    assert_eq!(client.next()?["html"], page("two"));
    Ok(())
}

#[test]
fn health_answers_while_an_edit_waits() -> Res {
    let studio = Studio::start(false)?;
    let lock = hyperframes_server::guard::lock_project(&studio.html_path())?;
    thread::scope(|scope| -> Res {
        let edit = scope.spawn(|| studio.post("/api/html", &json!({ "html": page("two") })).map(|r| r.status).map_err(|e| e.to_string()));
        thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        let status = studio.get("/api/health").map(|r| r.status);
        let elapsed = started.elapsed();
        drop(lock);
        assert_eq!(status?, 200);
        assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
        assert_eq!(edit.join().map_err(|_| "edit thread failed")??, 200);
        Ok(())
    })
}

#[cfg(unix)]
#[test]
fn linked_assets_and_project_files() -> Res {
    use std::os::unix::fs::symlink;
    let studio = Studio::start(false)?;
    fs::rename(studio.assets(), studio.dir.0.join("project/media"))?;
    fs::write(studio.dir.0.join("project/media/a.txt"), "A")?;
    symlink("media", studio.assets())?;
    assert_eq!(studio.get("/assets/a.txt")?.body, b"A");
    fs::remove_file(studio.assets())?;
    symlink(&studio.dir.0, studio.assets())?;
    studio.get("/assets/secret.txt")?.refused(404, "not-found")?;

    let linked = studio.dir.0.join("linked");
    fs::create_dir(&linked)?;
    symlink(studio.html_path(), linked.join("index.html"))?;
    let bind = |project: PathBuf| -> Res<Option<String>> {
        let config = ServeConfig { project, host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: 0, studio_dir: None };
        Ok(tokio::runtime::Runtime::new()?.block_on(Server::bind(config)).err().map(|e| e.code))
    };
    assert_eq!(bind(linked.clone())?.as_deref(), Some("access-denied"));
    fs::remove_file(linked.join("index.html"))?;
    fs::create_dir(linked.join("pages"))?;
    fs::write(linked.join("pages/main.html"), page("inside"))?;
    symlink("pages/main.html", linked.join("index.html"))?;
    assert_eq!(bind(linked)?, None);
    Ok(())
}

#[test]
fn a_stub_bridge_is_named_in_every_answer() -> Res {
    let studio = Studio::start(false)?;
    let stub = !bridge_can_patch();
    let (mut client, _) = studio.connect()?;
    client.send(&json!({ "type": "frame", "scale": 0.1 }))?;
    let warned = |list: &Value| list.as_array().map(|w| !w.is_empty());
    assert_eq!(warned(&client.wait("frame")?["warnings"]), Some(stub));
    assert_eq!(studio.get("/api/frame?scale=0.1")?.head.contains("x-warning: "), stub);
    let still = studio.post("/api/export", &json!({ "format": "png", "scale": 0.1 }))?;
    assert_eq!(still.head.contains("x-warning: "), stub);
    let project = studio.get("/api/project")?.json()?;
    assert_eq!((warned(&project["info"]["warnings"]), warned(&project["timeline"]["warnings"])), (Some(stub), Some(stub)));
    let lint = studio.get("/api/lint")?.json()?;
    assert_eq!(lint["findings"].to_string().contains("bridge-unavailable"), stub);
    let lottie = studio.post("/api/export", &json!({ "format": "lottie" }))?;
    if stub {
        return lottie.refused(501, "bridge-unavailable");
    }
    assert_eq!(lottie.status, 200);
    Ok(())
}
