use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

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
        &["effects", "--bogus", "--json"],
    ] {
        let (code, v) = json_run(&d, args)?;
        assert_eq!((code, &v["error"]["code"]), (2, &json!("usage_error")), "{args:?}: {v}");
    }
    let (_, v) = json_run(&d, &["patch", ".", "--op", r#"{"op":"nope"}"#, "--json"])?;
    assert!(v["error"]["hint"].as_str().ok_or("no hint")?.contains("set_text"));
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
    assert_eq!(v["steps"][1]["status"], "skipped", "{v}");
    if v["steps"][0]["status"] != "skipped" {
        assert!(v["steps"][0]["detail"].as_str().ok_or("no detail")?.contains("broken proof"));
    }
    Ok(())
}
