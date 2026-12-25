use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use hyperframes_server::store::bridge_can_patch;
use rattlefx_engine::model::Project;
use rattlefx_engine::session::StudioSession;
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn Error>>;

const HTML: &str = r#"<!doctype html><html><body><div id="root" data-composition-id="main" data-start="0" data-duration="2" data-width="640" data-height="360" data-fps="30"><h1 id="title" class="clip" data-start="0" data-duration="2" data-track-index="0">Hi</h1></div></body></html>"#;

fn dir(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let dir = std::env::temp_dir().join(format!("hf-commands-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("index.html"), HTML)?;
    Ok(dir)
}

fn run(dir: &Path, args: &[&str]) -> Result<(i32, String), Box<dyn Error>> {
    let out = Command::new(env!("CARGO_BIN_EXE_hyperframes")).args(args).current_dir(dir).output()?;
    Ok((out.status.code().ok_or("killed")?, String::from_utf8(out.stdout)?))
}

fn json_run(dir: &Path, args: &[&str]) -> Result<(i32, Value), Box<dyn Error>> {
    let (code, out) = run(dir, args)?;
    assert_eq!(out.lines().count(), 1, "{args:?}: {out}");
    Ok((code, serde_json::from_str(&out)?))
}

#[test]
fn inspection_and_catalogs() -> TestResult {
    let d = dir("inspect")?;
    for command in ["check", "lint", "validate", "info", "timeline"] {
        let (code, before) = json_run(&d, &["--json", command])?;
        assert_eq!(code, json_run(&d, &[command, "--json"])?.0, "{command}");
        assert!(before["_meta"]["version"].is_string(), "{command}: {before}");
        assert!(!run(&d, &[command])?.1.is_empty(), "{command}");
    }
    let (_, info) = json_run(&d, &["info", "--json"])?;
    assert_ne!(info["verification"]["status"], "verified");
    for command in ["effects", "commands"] {
        let (code, v) = json_run(&d, &[command, "--search", "zzzz-nothing", "--json"])?;
        assert_eq!((code, &v["count"], &v["ok"]), (0, &json!(0), &json!(true)));
    }
    let (code, v) = json_run(&d, &["effects", "--presets", "--json"])?;
    assert_eq!(code, 0);
    assert!(v["presets"].is_array());
    std::fs::write(d.join("index.html"), "<p>no composition</p>")?;
    let (code, v) = json_run(&d, &["check", "--json"])?;
    if bridge_can_patch() {
        assert_eq!(code, 1, "{v}");
    }
    assert!(v["findings"].is_array(), "{v}");
    let (code, v) = json_run(&d, &["check", "missing.html", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("not-found")));
    Ok(())
}

#[test]
fn usage_errors_exit_2() -> TestResult {
    let d = dir("usage")?;
    for args in [
        &["exec", ".", "comp.new", "--params", "[1]", "--json"][..],
        &["patch", ".", "--op", r#"{"op":"nope"}"#, "--json"],
        &["patch", ".", "--op", "{", "--json"],
        &["patch", ".", "--op", r#"{"op":"set_text","element_id":"title","text":"a","txet":"b"}"#, "--json"],
        &["effects", "--bogus", "--json"],
        &["effects", "--bogus", "--json=true"],
        &["effects", "--json=maybe"],
    ] {
        let (code, v) = json_run(&d, args)?;
        assert_eq!((code, &v["error"]["code"]), (2, &json!("usage_error")), "{args:?}: {v}");
    }
    let (_, v) = json_run(&d, &["patch", ".", "--op", r#"{"op":"nope"}"#, "--json"])?;
    assert!(v["error"]["hint"].as_str().ok_or("no hint")?.contains("set_text"));
    Ok(())
}

#[test]
fn json_covers_help_and_version() -> TestResult {
    let d = dir("help")?;
    for args in [&["--json", "--version"][..], &["--version", "--json"], &["render", "--version", "--json=true"]] {
        let (code, v) = json_run(&d, args)?;
        assert_eq!((code, &v["ok"], &v["version"]), (0, &json!(true), &json!(env!("CARGO_PKG_VERSION"))), "{args:?}");
    }
    for args in [&["--help", "--json"][..], &["--json", "help", "render"], &["render", "--help", "--json"]] {
        let (code, v) = json_run(&d, args)?;
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{args:?}");
        assert!(v["help"].as_str().ok_or("no help")?.contains("Usage:"), "{args:?}: {v}");
    }
    for args in [&["--json=true", "effects"][..], &["effects", "--json=true"]] {
        assert_eq!(json_run(&d, args)?.0, 0, "{args:?}");
    }
    for args in [&["--json=false", "effects"][..], &["effects", "--json=false"], &["--json=false", "--version"]] {
        let (code, out) = run(&d, args)?;
        assert_eq!((code, out.starts_with('{')), (0, false), "{args:?}: {out}");
    }
    Ok(())
}

#[test]
fn a_closed_pipe_is_quiet() -> TestResult {
    let d = dir("pipe")?;
    for args in [&["effects"][..], &["effects", "--json"], &["--help"]] {
        let (reader, writer) = std::io::pipe()?;
        drop(reader);
        let out = Command::new(env!("CARGO_BIN_EXE_hyperframes")).args(args).current_dir(&d).stdout(writer).output()?;
        assert_eq!((out.status.code(), out.stderr.len()), (Some(0), 0), "{args:?}");
    }
    Ok(())
}

/// The shell opens the device, so the tested program never gets its name.
#[cfg(target_os = "linux")]
#[test]
fn lost_output_is_a_failure() -> TestResult {
    let d = dir("full")?;
    for args in ["effects", "effects --json", "--help", "--version --json", "preview --port 0 --json"] {
        let out = Command::new("sh")
            .args(["-c", &format!("exec \"$0\" {args} > /dev/full"), env!("CARGO_BIN_EXE_hyperframes")])
            .current_dir(&d)
            .output()?;
        assert_eq!(out.status.code(), Some(1), "{args}");
        assert!(String::from_utf8(out.stderr)?.contains("stdout"), "{args}");
    }
    Ok(())
}

#[test]
fn ecproj_is_not_html() -> TestResult {
    let d = dir("kind")?;
    std::fs::write(d.join("p.ecproj"), StudioSession::default().project.save_ecproj_str()?)?;
    let op = r#"{"op":"set_text","element_id":"title","text":"a"}"#;
    for args in [
        &["check", "p.ecproj", "--json"][..],
        &["preview", "p.ecproj", "--port", "0", "--json"],
        &["patch", "p.ecproj", "--op", op, "--json"],
        &["add", "kinetic-title", "--into", "p.ecproj", "--json"],
    ] {
        let (code, v) = json_run(&d, args)?;
        assert_eq!((code, &v["error"]["code"]), (1, &json!("unsupported-input")), "{args:?}: {v}");
    }
    for args in [&["info", "p.ecproj", "--json"][..], &["timeline", "p.ecproj", "--json"]] {
        let (code, v) = json_run(&d, args)?;
        assert_eq!(code, 0, "{args:?}: {v}");
    }
    Ok(())
}

#[test]
fn patch_edits_or_says_the_bridge_cannot() -> TestResult {
    let d = dir("patch")?;
    let op = r#"[{"op":"set_text","element_id":"title","text":"Changed"}]"#;
    let (code, v) = json_run(&d, &["patch", ".", "--op", op, "--json"])?;
    let html = std::fs::read_to_string(d.join("index.html"))?;
    if bridge_can_patch() {
        assert_eq!((code, &v["changed"]), (0, &json!(true)), "{v}");
        assert!(html.contains("Changed"));
    } else {
        assert_eq!((code, &v["error"]["code"]), (1, &json!("bridge-unavailable")), "{v}");
        assert_eq!(html, HTML);
    }
    Ok(())
}

#[test]
fn exec_changes_ecproj_and_respects_failures() -> TestResult {
    let d = dir("exec")?;
    let file = d.join("p.ecproj");
    let mut session = StudioSession::default();
    session.dispatch("comp.new", json!({}))?;
    let original = session.project.save_ecproj_str()?;
    std::fs::write(&file, &original)?;
    let args = ["exec", "p.ecproj", "comp.new", "--params", r#"{"name":"Second"}"#, "--json"];

    let mut permissions = std::fs::metadata(&file)?.permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions.clone())?;
    let (code, v) = json_run(&d, &args)?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("io-error")), "{v}");
    assert_eq!(std::fs::read_to_string(&file)?, original);

    std::fs::remove_file(&file)?;
    std::fs::write(&file, &original)?;
    let (code, v) = json_run(&d, &args)?;
    assert_eq!((code, &v["changed"]), (0, &json!(true)), "{v}");
    let saved = Project::load_ecproj_str(&std::fs::read_to_string(&file)?)?;
    assert!(saved != session.project);

    let (code, v) = json_run(&d, &["exec", "p.ecproj", "comp.nwe", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("unknown-command")), "{v}");
    assert!(v["error"]["hint"].as_str().ok_or("no hint")?.contains("comp.new"));
    let (code, v) = json_run(&d, &["exec", "p.ecproj", "edit.undo", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("nothing-to-undo")), "{v}");
    let (code, v) = json_run(&d, &["exec", "p.ecproj", "file.new", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("command-refused")), "{v}");
    Ok(())
}

#[test]
fn parallel_exec_keeps_every_edit() -> TestResult {
    let d = dir("parallel")?;
    let file = d.join("p.ecproj");
    let mut session = StudioSession::default();
    session.dispatch("comp.new", json!({}))?;
    std::fs::write(&file, session.project.save_ecproj_str()?)?;
    let runs: Vec<_> = (0..12)
        .map(|_| {
            Command::new(env!("CARGO_BIN_EXE_hyperframes"))
                .args(["exec", "p.ecproj", "layer.newSolid"])
                .current_dir(&d)
                .stdout(Stdio::null())
                .spawn()
        })
        .collect::<Result<_, _>>()?;
    for mut run in runs {
        assert!(run.wait()?.success());
    }
    let layers = |p: &Project| p.active_comp().map(|c| c.layers.len());
    let saved = Project::load_ecproj_str(&std::fs::read_to_string(&file)?)?;
    assert_eq!(layers(&saved), layers(&session.project).map(|n| n + 12));
    Ok(())
}

#[test]
fn exec_never_writes_other_output_over_the_project() -> TestResult {
    let d = dir("self")?;
    let file = d.join("p.ecproj");
    let mut session = StudioSession::default();
    session.dispatch("comp.new", json!({}))?;
    let original = session.project.save_ecproj_str()?;
    std::fs::write(&file, &original)?;
    for path in ["p.ecproj", "./p.ecproj"] {
        let params = json!({ "path": path }).to_string();
        let (code, v) = json_run(&d, &["exec", "p.ecproj", "comp.saveFrameAs", "--params", &params, "--json"])?;
        assert_eq!((code, &v["error"]["code"]), (1, &json!("output-is-project")), "{v}");
    }
    assert_eq!(std::fs::read_to_string(&file)?, original);
    let (code, v) = json_run(&d, &["exec", "p.ecproj", "comp.saveFrameAs", "--params", r#"{"path":"f.png"}"#, "--json"])?;
    assert_eq!(code, 0, "{v}");
    assert!(d.join("f.png").is_file());
    Ok(())
}

#[test]
fn add_and_preview_fail_cleanly() -> TestResult {
    let d = dir("add")?;
    let (code, v) = json_run(&d, &["add", "no-such-block", "--json"])?;
    assert_eq!((code, &v["ok"]), (1, &json!(false)), "{v}");
    assert_eq!(std::fs::read_to_string(d.join("index.html"))?, HTML);
    let (code, v) = json_run(&d, &["preview", "missing", "--port", "0", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("not-found")), "{v}");
    Ok(())
}

#[test]
fn doctor_and_verify() -> TestResult {
    let d = dir("system")?;
    let (code, v) = json_run(&d, &["doctor", "--json"])?;
    assert_eq!(code, 0, "{v}");
    let (code, v) = json_run(&d, &["verify", "--repo", ".", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (1, &json!("not-found")), "{v}");
    std::fs::create_dir_all(d.join("verification"))?;
    let (code, v) = json_run(&d, &["verify", "--repo", ".", "--json"])?;
    assert_eq!((code, &v["ok"], &v["passed"], &v["skipped"]), (1, &json!(false), &json!(0), &json!(4)), "{v}");
    let (code, text) = run(&d, &["verify", "--repo", "."])?;
    assert_eq!(code, 1);
    assert!(text.contains("nothing was verified") && text.contains("not verified: proof-lint"), "{text}");
    std::fs::create_dir_all(d.join("tools"))?;
    std::fs::write(d.join("tools/check_proofs.py"), "print('broken proof'); raise SystemExit(1)")?;
    std::fs::write(d.join("tools/verify-antt.sh"), "exit 0")?;
    let out = Command::new(env!("CARGO_BIN_EXE_hyperframes"))
        .args(["verify", "--repo", ".", "--json"])
        .current_dir(&d)
        .env("ANTT", d.join("no-antt"))
        .output()?;
    let v: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(out.status.code(), Some(1), "{v}");
    assert_eq!((&v["steps"][2]["name"], &v["steps"][2]["status"]), (&json!("antt-kernel"), &json!("skipped")), "{v}");
    if v["steps"][0]["status"] != "skipped" {
        assert!(v["steps"][0]["detail"].as_str().ok_or("no detail")?.contains("broken proof"));
    }
    Ok(())
}
