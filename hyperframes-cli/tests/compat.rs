//! CLI compatibility tests for cook4 HyperFrames invocations.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hyperframes_server::store::bridge_can_patch;
use rattlefx_engine::export::decode_image_bytes;
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn Error>>;

const CLEAN_1080P_HTML: &str = r#"<!doctype html><html><body style="background:#111111"><div id="root" data-composition-id="main" data-start="0" data-duration="0.1" data-width="1920" data-height="1080" data-fps="24"><h1 id="title" class="clip" data-start="0" data-duration="0.1" data-track-index="0" style="position:absolute;left:480px;top:440px;width:960px;height:200px;color:#ffffff;font-size:64px">Ready</h1></div></body></html>"#;

const LOW_CONTRAST_HTML: &str = r#"<!doctype html><html><body style="background:#111111"><div id="root" data-composition-id="main" data-start="0" data-duration="1" data-width="1920" data-height="1080" data-fps="24"><h1 id="title" class="clip" data-start="0" data-duration="1" data-track-index="0" style="position:absolute;left:480px;top:440px;width:960px;height:200px;color:#222222;font-size:64px">Dim</h1></div></body></html>"#;

const TINY_4_3_HTML: &str = r#"<!doctype html><html><body style="background:#111111"><div id="root" data-composition-id="main" data-start="0" data-duration="0.5" data-width="64" data-height="48" data-fps="10"><h1 id="title" class="clip" data-start="0" data-duration="0.5" data-track-index="0" style="position:absolute;left:8px;top:12px;width:48px;height:24px;color:#ffffff">Hi</h1></div></body></html>"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Result<Self, Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("hf-compat-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_raw(cwd: &Path, args: &[&str]) -> Result<(i32, String, String), Box<dyn Error>> {
    let out = Command::new(env!("CARGO_BIN_EXE_hyperframes")).args(args).current_dir(cwd).output()?;
    Ok((
        out.status.code().ok_or("killed")?,
        String::from_utf8(out.stdout)?,
        String::from_utf8(out.stderr)?,
    ))
}

fn run_json(cwd: &Path, args: &[&str]) -> Result<(i32, Value), Box<dyn Error>> {
    let (code, stdout, stderr) = run_raw(cwd, args)?;
    assert_eq!(stdout.lines().count(), 1, "{args:?}: stdout={stdout:?} stderr={stderr:?}");
    Ok((code, serde_json::from_str(&stdout)?))
}

fn mp4_avc_dimensions(bytes: &[u8]) -> Option<(u16, u16)> {
    let stsd = bytes.windows(4).position(|w| w == b"stsd")?;
    let entry = stsd + 4 + 8;
    let codec = bytes.get(entry + 4..entry + 8)?;
    if codec != b"avc1" && codec != b"avc3" {
        return None;
    }
    let u16_at = |at: usize| Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    Some((u16_at(entry + 32)?, u16_at(entry + 34)?))
}

#[test]
fn browser_command_reports_native_without_browser() -> TestResult {
    let tmp = TempDir::new("browser")?;
    for args in [&["browser"][..], &["browser", "path"], &["browser", "ensure"]] {
        let (code, stdout, _) = run_raw(&tmp.0, args)?;
        assert_eq!(code, 0, "{args:?}");
        assert_eq!(stdout.trim(), "native (no browser required)", "{args:?}");

        let mut json_args = args.to_vec();
        json_args.push("--json");
        let (code, v) = run_json(&tmp.0, &json_args)?;
        assert_eq!(code, 0, "{json_args:?}: {v}");
        assert_eq!(v["ok"], json!(true));
        assert_eq!(v["browser"], json!("native"));
        assert_eq!(v["required"], json!(false));
        assert_eq!(v["path"], Value::Null);
        assert_eq!(v["engine"], json!("hyperrattle"));
    }

    let (code, v) = run_json(&tmp.0, &["browser", "bogus", "--json"])?;
    assert_eq!((code, &v["error"]["code"]), (2, &json!("usage_error")));
    Ok(())
}

#[test]
fn init_accepts_example_alias_resolution_skill_and_non_interactive() -> TestResult {
    let tmp = TempDir::new("init")?;
    let proj = tmp.path("launch");
    let proj_str = proj.to_str().ok_or("utf8")?;
    let (code, v) = run_json(
        &tmp.0,
        &[
            "init",
            proj_str,
            "--example",
            "blank",
            "--resolution",
            "landscape",
            "--skill",
            "product-launch-video",
            "--non-interactive",
            "--json",
        ],
    )?;
    assert_eq!(code, 0, "{v}");
    assert_eq!((&v["ok"], &v["width"], &v["height"]), (&json!(true), &json!(1920), &json!(1080)));
    let html = fs::read_to_string(proj.join("index.html"))?;
    assert!(html.contains(r#"data-width="1920""#) && html.contains(r#"data-height="1080""#), "{html}");

    let portrait = tmp.path("portrait");
    let (code, v) = run_json(
        &tmp.0,
        &["init", portrait.to_str().ok_or("utf8")?, "--resolution", "portrait", "--non-interactive", "--json"],
    )?;
    assert_eq!((code, &v["width"], &v["height"]), (0, &json!(1080), &json!(1920)));

    let overridden = tmp.path("override");
    let (code, v) = run_json(
        &tmp.0,
        &[
            "init",
            overridden.to_str().ok_or("utf8")?,
            "--resolution",
            "720p",
            "--width",
            "800",
            "--json",
        ],
    )?;
    assert_eq!((code, &v["width"], &v["height"]), (0, &json!(800), &json!(720)));

    let custom = tmp.path("custom");
    let (code, v) = run_json(&tmp.0, &["init", custom.to_str().ok_or("utf8")?, "--resolution", "640x480", "--json"])?;
    assert_eq!((code, &v["width"], &v["height"]), (0, &json!(640), &json!(480)));

    for bad in ["bogus", "8x8", "20000x1080", "100xabc"] {
        let reject = tmp.path("reject");
        let (code, v) = run_json(&tmp.0, &["init", reject.to_str().ok_or("utf8")?, "--resolution", bad, "--json"])?;
        assert_eq!((code, &v["error"]["code"]), (2, &json!("usage_error")), "{bad}: {v}");
        assert!(!reject.exists(), "{bad}");
    }
    Ok(())
}

#[test]
fn check_strict_and_compat_flags() -> TestResult {
    let tmp = TempDir::new("check")?;
    let clean = tmp.path("clean");
    fs::create_dir_all(&clean)?;
    fs::write(clean.join("index.html"), CLEAN_1080P_HTML)?;

    let (code, v) = run_json(
        &tmp.0,
        &[
            "check",
            clean.to_str().ok_or("utf8")?,
            "--strict",
            "--no-contrast",
            "--samples",
            "9",
            "--json",
        ],
    )?;
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");

    let (code, v) = run_json(
        &tmp.0,
        &[
            "check",
            clean.to_str().ok_or("utf8")?,
            "--strict",
            "--verbose",
            "--samples",
            "9",
            "--at",
            "0,0.05",
            "--at-transitions",
            "--no-contrast",
            "--snapshots",
            "--frame-check",
            "--low-memory-mode",
            "--tolerance",
            "2",
            "--timeout",
            "30000",
            "--workers",
            "2",
            "--caption-zone",
            "bottom",
            "--json",
        ],
    )?;
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");

    if bridge_can_patch() {
        let dim = tmp.path("dim");
        fs::create_dir_all(&dim)?;
        fs::write(dim.join("index.html"), LOW_CONTRAST_HTML)?;
        let dim_str = dim.to_str().ok_or("utf8")?;

        let (code, v) = run_json(&tmp.0, &["check", dim_str, "--json"])?;
        assert_eq!(code, 0, "{v}");
        assert!(v["warningCount"].as_u64().unwrap_or(0) >= 1, "{v}");

        let (code, v) = run_json(&tmp.0, &["check", dim_str, "--strict", "--json"])?;
        assert_eq!((code, &v["ok"]), (1, &json!(false)), "{v}");

        let (code, v) = run_json(&tmp.0, &["check", dim_str, "--strict", "--no-contrast", "--samples", "9", "--json"])?;
        assert_eq!((code, &v["ok"], &v["warningCount"]), (0, &json!(true), &json!(0)), "{v}");
    }

    for bad_args in [&["check", ".", "--workers", "0", "--json"][..], &["check", ".", "--samples", "0", "--json"]] {
        let (code, v) = run_json(&clean, bad_args)?;
        assert_eq!((code, &v["error"]["code"]), (2, &json!("usage_error")), "{bad_args:?}: {v}");
    }
    Ok(())
}

#[test]
fn render_composition_resolution_strict_and_compat_flags() -> TestResult {
    let tmp = TempDir::new("render")?;
    let proj = tmp.path("proj");
    fs::create_dir_all(&proj)?;
    fs::write(proj.join("alt.html"), CLEAN_1080P_HTML)?;
    let proj_str = proj.to_str().ok_or("utf8")?;

    let out_720 = tmp.path("out720.mp4");
    let (code, v) = run_json(
        &tmp.0,
        &[
            "render",
            proj_str,
            "-c",
            "alt.html",
            "--quality",
            "delivery",
            "--fps",
            "24",
            "--resolution",
            "720p",
            "--workers",
            "4",
            "--skill",
            "motion-graphics",
            "--low-memory-mode",
            "-o",
            out_720.to_str().ok_or("utf8")?,
            "--json",
        ],
    )?;
    assert_eq!(code, 0, "{v}");
    assert_eq!((&v["width"], &v["height"]), (&json!(1280), &json!(720)), "{v}");
    assert_eq!(mp4_avc_dimensions(&fs::read(&out_720)?), Some((1280, 720)));

    let out_4k = tmp.path("out4k.mp4");
    let (code, v) = run_json(
        &tmp.0,
        &[
            "render",
            proj_str,
            "-c",
            "alt.html",
            "--quality",
            "delivery",
            "--fps",
            "24",
            "--resolution",
            "landscape-4k",
            "--workers",
            "4",
            "--skill",
            "motion-graphics",
            "--low-memory-mode",
            "-o",
            out_4k.to_str().ok_or("utf8")?,
            "--json",
        ],
    )?;
    assert_eq!(code, 0, "{v}");
    assert_eq!((&v["width"], &v["height"]), (&json!(3840), &json!(2160)), "{v}");
    assert_eq!(mp4_avc_dimensions(&fs::read(&out_4k)?), Some((3840, 2160)));

    let tiny = tmp.path("tiny.html");
    fs::write(&tiny, TINY_4_3_HTML)?;
    let out_png = tmp.path("resized.png");
    let (code, v) = run_json(
        &tmp.0,
        &[
            "render",
            tiny.to_str().ok_or("utf8")?,
            "--resolution",
            "160x90",
            "-o",
            out_png.to_str().ok_or("utf8")?,
            "--json",
        ],
    )?;
    assert_eq!((code, &v["width"], &v["height"]), (0, &json!(160), &json!(90)), "{v}");
    let decoded = decode_image_bytes(&fs::read(&out_png)?)?;
    assert_eq!((decoded.width, decoded.height), (160, 90));

    if bridge_can_patch() {
        let broken = tmp.path("broken.html");
        fs::write(&broken, "<p>no composition</p>")?;
        let blocked = tmp.path("blocked.mp4");
        let (code, v) = run_json(
            &tmp.0,
            &[
                "render",
                broken.to_str().ok_or("utf8")?,
                "--strict",
                "-o",
                blocked.to_str().ok_or("utf8")?,
                "--json",
            ],
        )?;
        assert_eq!((code, &v["error"]["code"]), (1, &json!("lint-failed")), "{v}");
        assert!(!blocked.exists());
    }

    for bad_args in [
        &["render", proj_str, "-c", "alt.html", "--workers", "0", "--json"][..],
        &["render", proj_str, "-c", "alt.html", "--resolution", "not-a-res", "--json"],
    ] {
        let (code, v) = run_json(&tmp.0, bad_args)?;
        assert_eq!((code, &v["error"]["code"]), (2, &json!("usage_error")), "{bad_args:?}: {v}");
    }
    Ok(())
}

#[test]
fn snapshot_accepts_zoom_compat_flags() -> TestResult {
    let tmp = TempDir::new("snapshot")?;
    fs::write(tmp.path("index.html"), TINY_4_3_HTML)?;
    let (code, v) = run_json(
        &tmp.0,
        &["snapshot", ".", "--at", "0", "--zoom", "#title", "--zoom-scale", "2", "--json"],
    )?;
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    Ok(())
}
