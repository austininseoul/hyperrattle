//! Runs the binary and decodes the files it wrote.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hyperframes_server::store::bridge_can_patch;
use rattlefx_engine::aep::export::export_aep;
use rattlefx_engine::export::{decode_gif, decode_image_bytes, read_exr_image};
use rattlefx_engine::lottie::{import_dotlottie, import_lottie_json};
use rattlefx_engine::model::{FootageItem, FootageKind, FrameRate, ImageF32, Layer, Project, ProjectItem};
use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

const HTML: &str = r#"<!doctype html><html><body><div id="root" data-composition-id="main" data-start="0" data-duration="1" data-width="64" data-height="48" data-fps="10"><h1 id="t" class="clip" data-start="0" data-duration="1" data-track-index="0">Hi</h1></div></body></html>"#;

struct Dir(PathBuf);

impl Dir {
    /// Holds `p.ecproj`: 64x48, 10 fps, 1 s, a red solid over the frame and a small blue one.
    fn new(name: &str) -> Result<Self, Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("hf-media-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("p.ecproj"), project()?.save_ecproj_str()?)?;
        Ok(Self(dir))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn run(&self, args: &[&str]) -> Result<(i32, Value), Box<dyn Error>> {
        let out = Command::new(env!("CARGO_BIN_EXE_hyperframes")).arg("--json").args(args).current_dir(&self.0).output()?;
        let value = serde_json::from_slice(&out.stdout).map_err(|e| format!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stderr)))?;
        Ok((out.status.code().ok_or("killed")?, value))
    }

    fn ok(&self, args: &[&str]) -> Result<Value, Box<dyn Error>> {
        let (code, value) = self.run(args)?;
        assert_eq!((code, &value["ok"]), (0, &Value::Bool(true)), "{args:?}: {value}");
        Ok(value)
    }

    fn fails(&self, args: &[&str], error: &str) -> TestResult {
        let (code, value) = self.run(args)?;
        let expected = if error == "usage_error" { 2 } else { 1 };
        assert_eq!((code, value["error"]["code"].as_str()), (expected, Some(error)), "{args:?}: {value}");
        Ok(())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project() -> Result<Project, Box<dyn Error>> {
    let mut project = Project::new("p");
    let id = project.create_comp("main", 64, 48, FrameRate::from_f64(10.0), 1.0);
    let layers =
        vec![Layer::new_solid(100, "blue", 8, 8, [0.0, 0.0, 1.0, 1.0], 1.0), Layer::new_solid(101, "red", 64, 48, [1.0, 0.0, 0.0, 1.0], 1.0)];
    project.comp_by_id_mut(id).ok_or("comp")?.layers = layers;
    Ok(project)
}

/// Checks the bottom right pixel; the blue solid covers the top left.
fn assert_red(image: &ImageF32, width: u32, height: u32) {
    assert_eq!((image.width, image.height), (width, height));
    let last = &image.data[image.data.len() - 4..];
    assert!(last[0] > 0.8 && last[1] < 0.3 && last[2] < 0.3, "last pixel is {last:?}");
}

/// Width and height from the first visual sample entry, whose type is one of `codecs`.
fn sample_entry_size(bytes: &[u8], codecs: &[&[u8; 4]]) -> Option<(u16, u16)> {
    let stsd = bytes.windows(4).position(|w| w == b"stsd")?;
    let entry = stsd + 4 + 8;
    if !codecs.iter().any(|c| bytes.get(entry + 4..entry + 8) == Some(c.as_slice())) {
        return None;
    }
    let u16_at = |at: usize| Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    Some((u16_at(entry + 32)?, u16_at(entry + 34)?))
}

#[test]
fn stills_have_the_right_pixels() -> TestResult {
    let dir = Dir::new("stills")?;
    for (name, magic) in [("a.png", &b"\x89PNG"[..]), ("a.jpg", b"\xff\xd8\xff"), ("a.exr", b"\x76\x2f\x31\x01")] {
        let v = dir.ok(&["render", "p.ecproj", "-o", name, "--time", "0.5"])?;
        let bytes = fs::read(dir.path(name))?;
        assert!(bytes.starts_with(magic), "{name}");
        assert_eq!(v["bytes"], bytes.len());
        assert_eq!(v["frames"], 1);
        let image = if name == "a.exr" { read_exr_image(&bytes)? } else { decode_image_bytes(&bytes)? };
        assert_red(&image, 64, 48);
    }
    dir.ok(&["render", "p.ecproj", "-o", "half.png", "--scale", "0.5"])?;
    assert_red(&decode_image_bytes(&fs::read(dir.path("half.png"))?)?, 32, 24);
    Ok(())
}

#[test]
fn videos_carry_the_requested_codec_and_size() -> TestResult {
    let dir = Dir::new("videos")?;
    let cases: [(&str, &str, &[&[u8; 4]]); 4] = [
        ("h264", "new/dir/h264.mp4", &[b"avc1", b"avc3"]),
        ("hevc", "hevc.mp4", &[b"hvc1", b"hev1"]),
        ("av1", "av1.mp4", &[b"av01"]),
        ("prores", "p.mov", &[b"apch", b"apcn", b"apcs", b"apco", b"ap4h", b"ap4x"]),
    ];
    for (format, name, codecs) in cases {
        let v = dir.ok(&["render", "p.ecproj", "-o", name, "--format", format, "--start", "0.2", "--end", "0.5"])?;
        let bytes = fs::read(dir.path(name))?;
        assert_eq!(bytes.get(4..8), Some(&b"ftyp"[..]), "{format}");
        assert_eq!(sample_entry_size(&bytes, codecs), Some((64, 48)), "{format}");
        assert_eq!((v["frames"].as_u64(), v["fps"].as_f64()), (Some(3), Some(10.0)), "{format}");
        for key in ["parse_ms", "render_ms", "encode_ms", "total_ms", "fps_achieved"] {
            assert!(v["timings"][key].as_f64().is_some_and(|ms| ms > 0.0), "{format} {key}: {v}");
        }
        assert!(v["timings"]["compile_ms"].is_number());
    }

    dir.ok(&["render", "p.ecproj", "-o", "v.webm", "--end", "0.3"])?;
    let webm = fs::read(dir.path("v.webm"))?;
    assert!(webm.starts_with(b"\x1a\x45\xdf\xa3"));
    assert!(webm.windows(5).any(|w| w == b"V_VP9"));

    dir.ok(&["render", "p.ecproj", "-o", "v.gif", "--end", "0.4", "--fps", "5"])?;
    let (frames, _) = decode_gif(&fs::read(dir.path("v.gif"))?)?;
    assert_eq!(frames.len(), 2);
    assert_red(&frames[1], 64, 48);

    let v = dir.ok(&["render", "p.ecproj"])?;
    assert_eq!(v["output"], "p.mp4");
    assert!(dir.path("p.mp4").is_file());
    Ok(())
}

#[test]
fn a_refused_render_leaves_the_old_file() -> TestResult {
    let dir = Dir::new("errors")?;
    let keep = |name: &str| fs::write(dir.path(name), "old");
    keep("old.mp4")?;
    keep("old.png")?;
    for (args, code) in [
        (&["-o", "old.mp4", "--start", "0.8", "--end", "0.2"][..], "invalid-range"),
        (&["-o", "old.mp4", "--end", "9"], "invalid-range"),
        (&["-o", "old.mp4", "--scale", "0"], "invalid-scale"),
        (&["-o", "old.mp4", "--scale", "2"], "invalid-scale"),
        (&["-o", "old.mp4", "--format", "png"], "format-mismatch"),
        (&["-o", "old.png", "--format", "h264"], "format-mismatch"),
        (&["-o", "old.png", "--time", "7"], "invalid-time"),
        (&["-o", "old.mp4", "--format", "nope"], "invalid-format"),
        (&["-o", "x.avi"], "unsupported-output"),
        (&["-o", "x.html"], "invalid-format"),
        (&["-o", "old.png", "--time", "-1"], "invalid-time"),
        (&["-o", "old.mp4", "--start", "-1"], "invalid-range"),
        (&["-o", "old.mp4", "--end", "-0.5"], "invalid-range"),
        (&["-o", "old.mp4", "-f", "-5"], "invalid-fps"),
        (&["-o", "old.mp4", "-q", "nope"], "invalid-quality"),
        (&["-o", "x.lottie", "--time", "0"], "usage_error"),
        (&["-o", "."], "invalid-output"),
    ] {
        dir.fails(&[&["render", "p.ecproj"], args].concat(), code)?;
    }
    dir.fails(&["render", "missing.html"], "not-found")?;
    dir.fails(&["render", "old.png"], "unsupported-input")?;
    assert_eq!(fs::read(dir.path("old.mp4"))?, b"old");
    assert_eq!(fs::read(dir.path("old.png"))?, b"old");
    let names: Vec<_> = fs::read_dir(&dir.0)?.map(|e| e.map(|e| e.file_name())).collect::<Result<_, _>>()?;
    assert_eq!(names.len(), 3, "{names:?}");
    Ok(())
}

#[test]
fn never_replaces_media_that_the_project_uses() -> TestResult {
    let dir = Dir::new("sources")?;
    fs::write(dir.path("photo.png"), "photo")?;
    let mut project = project()?;
    let id = project.alloc_uid();
    project.add_item(ProjectItem::Footage(FootageItem::new(id, "photo", dir.path("photo.png"), FootageKind::Still)));
    fs::write(dir.path("p.ecproj"), project.save_ecproj_str()?)?;
    dir.fails(&["render", "p.ecproj", "-o", "photo.png"], "overwrites-source")?;
    dir.fails(&["snapshot", "p.ecproj", "--contact-sheet", "photo.png"], "overwrites-source")?;
    assert_eq!(fs::read(dir.path("photo.png"))?, b"photo");
    Ok(())
}

#[cfg(unix)]
#[test]
fn outputs_replace_only_plain_writable_files() -> TestResult {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
    let dir = Dir::new("outputs")?;
    dir.ok(&["export-lottie", "p.ecproj", "-o", "in.json"])?;
    let commands: [(&[&str], &str); 4] = [
        (&["render", "p.ecproj"], "png"),
        (&["export-lottie", "p.ecproj"], "json"),
        (&["import-lottie", "in.json"], "ecproj"),
        (&["snapshot", "p.ecproj", "--count", "1", "--contact-sheet"], "png"),
    ];
    for (i, (command, ext)) in commands.into_iter().enumerate() {
        let write = |name: &str| -> Vec<String> {
            let mut args: Vec<String> = command.iter().map(ToString::to_string).collect();
            if command[0] != "snapshot" {
                args.push("-o".to_string());
            }
            args.push(name.to_string());
            args
        };
        let run = |name: &str| dir.run(&write(name).iter().map(String::as_str).collect::<Vec<_>>());

        let fifo = format!("fifo{i}.{ext}");
        assert!(Command::new("mkfifo").arg(dir.path(&fifo)).status()?.success());
        let (code, v) = run(&fifo)?;
        assert_eq!((code, v["error"]["code"].as_str()), (1, Some("invalid-output")), "{command:?}: {v}");
        assert!(fs::metadata(dir.path(&fifo))?.file_type().is_fifo());

        let (file, link) = (format!("file{i}.{ext}"), format!("link{i}.{ext}"));
        fs::write(dir.path(&file), "old")?;
        symlink(&file, dir.path(&link))?;
        fs::set_permissions(dir.path(&file), fs::Permissions::from_mode(0o444))?;
        let (code, v) = run(&file)?;
        assert_eq!((code, v["error"]["code"].as_str()), (1, Some("io-error")), "{command:?}: {v}");
        assert_eq!(fs::read(dir.path(&file))?, b"old");

        fs::set_permissions(dir.path(&file), fs::Permissions::from_mode(0o600))?;
        let (code, v) = run(&link)?;
        assert_eq!(code, 0, "{command:?}: {v}");
        assert!(fs::symlink_metadata(dir.path(&link))?.is_symlink());
        assert_ne!(fs::read(dir.path(&file))?, b"old");
        assert_eq!(fs::metadata(dir.path(&file))?.permissions().mode() & 0o777, 0o600);
    }
    Ok(())
}

#[test]
fn accepts_the_names_of_the_reference_cli() -> TestResult {
    let dir = Dir::new("reference")?;
    for quality in ["looks", "standard", "delivery", "high", "draft", "full"] {
        dir.ok(&["render", "p.ecproj", "-o", "q.png", "-q", quality])?;
    }
    for (name, format, codec) in [("a.mp4", "mp4", "h264"), ("a.mov", "mov", "prores")] {
        let v = dir.ok(&["render", "p.ecproj", "-o", name, "--format", format, "-f", "5"])?;
        assert_eq!((v["format"].as_str(), v["fps"].as_f64()), (Some(codec), Some(5.0)));
    }
    for (args, out_dir) in [(&["--frames", "2", "-o", "s"][..], "s"), (&["--at", "0, 0.5", "--output", "t", "-q", "high"], "t")] {
        let v = dir.ok(&[&["snapshot", "p.ecproj"], args].concat())?;
        assert_eq!((v["outDir"].as_str(), v["frames"].as_array().map(Vec::len)), (Some(out_dir), Some(2)));
        assert_eq!(v["warnings"], Value::Array(Vec::new()));
    }
    dir.fails(&["snapshot", "p.ecproj", "--at", "-1, 0"], "invalid-time")
}

#[test]
fn renders_an_html_project_directory() -> TestResult {
    let dir = Dir::new("html")?;
    fs::write(dir.path("index.html"), HTML)?;
    let v = dir.ok(&["render", ".", "-o", "o.png", "--scale", "0.25"])?;
    let image = decode_image_bytes(&fs::read(dir.path("o.png"))?)?;
    assert_eq!((v["width"].as_u64(), v["height"].as_u64()), (Some(image.width.into()), Some(image.height.into())));
    let warnings = v["warnings"].as_array().ok_or("warnings")?;
    if bridge_can_patch() {
        assert_eq!((image.width, image.height), (16, 12));
    } else {
        assert_eq!(warnings.len(), 1, "a blank render must not look like success: {v}");
    }
    let v = dir.ok(&["snapshot", ".", "--count", "1", "--scale", "0.25"])?;
    assert_eq!(v["warnings"].as_array().map(Vec::len), Some(usize::from(!bridge_can_patch())), "{v}");
    Ok(())
}

#[test]
fn snapshot_sorts_and_separates_close_times() -> TestResult {
    let dir = Dir::new("snapshot")?;
    let v = dir.ok(&["snapshot", "p.ecproj", "--at", "0.9,0.1,0.1001,0.1"])?;
    let frames = v["frames"].as_array().ok_or("frames")?;
    let times: Vec<_> = frames.iter().filter_map(|f| f["time"].as_f64()).collect();
    assert_eq!(times, [0.1, 0.1001, 0.9]);
    let paths: Vec<_> = frames.iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(paths.is_sorted_by(|a, b| a < b), "{paths:?}");
    for path in paths {
        assert_red(&decode_image_bytes(&fs::read(dir.path(path))?)?, 64, 48);
    }
    let sheet = decode_image_bytes(&fs::read(dir.path("snapshots/contact-sheet.png"))?)?;
    assert_eq!(v["contactSheet"]["width"], sheet.width);
    assert_eq!((sheet.width, sheet.height), (128, 96));

    let v = dir.ok(&["snapshot", "p.ecproj", "--count", "2", "--out-dir", "s", "--contact-sheet", "c/sheet.png"])?;
    assert_eq!(v["frames"].as_array().map(Vec::len), Some(2));
    assert!(dir.path("c/sheet.png").is_file());
    dir.fails(&["snapshot", "p.ecproj", "--at", "5"], "invalid-time")?;
    dir.fails(&["snapshot", "p.ecproj", "--contact-sheet", "c.jpg"], "usage_error")
}

fn layer_count(path: &Path) -> Result<usize, Box<dyn Error>> {
    let project = Project::load_ecproj_str(&fs::read_to_string(path)?)?;
    Ok(project.active_comp().ok_or("comp")?.layers.len())
}

#[test]
fn lottie_round_trips() -> TestResult {
    let dir = Dir::new("lottie")?;
    dir.ok(&["export-lottie", "p.ecproj", "-o", "a.json"])?;
    dir.ok(&["export-lottie", "p.ecproj", "-o", "a.lottie"])?;
    dir.ok(&["render", "p.ecproj", "-o", "r.lottie"])?;
    assert_eq!(import_lottie_json(&fs::read_to_string(dir.path("a.json"))?, 1)?.comp.layers.len(), 2);
    for name in ["a.lottie", "r.lottie"] {
        let comp = import_dotlottie(&fs::read(dir.path(name))?, 1)?.comp;
        assert_eq!((comp.width, comp.height, comp.layers.len()), (64, 48, 2));
    }
    for name in ["a.json", "a.lottie"] {
        dir.ok(&["import-lottie", name, "-o", "back.ecproj"])?;
        assert_eq!(layer_count(&dir.path("back.ecproj"))?, 2);
        dir.ok(&["render", "back.ecproj", "-o", "back.png"])?;
        assert_red(&decode_image_bytes(&fs::read(dir.path("back.png"))?)?, 64, 48);
    }

    fs::write(
        dir.path("img.json"),
        r#"{"w":64,"h":48,"fr":10,"ip":0,"op":10,"assets":[{"id":"i","p":"x.png","u":"","w":8,"h":8}],
            "layers":[{"ty":2,"nm":"photo","refId":"i","ip":0,"op":10},{"ty":99,"nm":"odd","ip":0,"op":10}]}"#,
    )?;
    let v = dir.ok(&["import-lottie", "img.json", "-o", "img.ecproj"])?;
    let warnings = v["warnings"].to_string();
    assert!(warnings.contains("photo") && warnings.contains("ty=99"), "{warnings}");

    fs::write(dir.path("other.json"), "{}")?;
    dir.fails(&["import-lottie", "other.json", "-o", "x.ecproj"], "nothing-imported")?;
    dir.fails(&["import-lottie", "a.json", "-o", "a.mp4"], "unsupported-conversion")?;
    dir.fails(&["import-lottie", "gone.json", "-o", "x.ecproj"], "not-found")?;
    dir.fails(&["export-lottie", "p.ecproj", "-o", "a.mp4"], "unsupported-output")
}

#[test]
fn imports_aep() -> TestResult {
    let dir = Dir::new("aep")?;
    fs::write(dir.path("a.aep"), export_aep(&project()?).bytes)?;
    dir.ok(&["import-aep", "a.aep", "-o", "a.ecproj"])?;
    assert_eq!(layer_count(&dir.path("a.ecproj"))?, 2);
    fs::write(dir.path("bad.aep"), "not RIFX")?;
    dir.fails(&["import-aep", "bad.aep", "-o", "bad.ecproj"], "invalid-aep")?;
    assert!(!dir.path("bad.ecproj").exists());
    Ok(())
}

#[test]
fn conversion_never_loses_layers_silently() -> TestResult {
    let dir = Dir::new("convert")?;
    fs::write(dir.path("index.html"), HTML)?;
    fs::write(dir.path("out.html"), "old")?;
    if bridge_can_patch() {
        dir.ok(&["convert", "p.ecproj", "-o", "out.html"])?;
        dir.ok(&["convert", "out.html", "-o", "again.ecproj"])?;
        assert!(layer_count(&dir.path("again.ecproj"))? >= 2);
        dir.ok(&["convert", "index.html", "-o", "o.ecproj"])?;
        assert!(layer_count(&dir.path("o.ecproj"))? >= 1);
    } else {
        dir.fails(&["convert", "p.ecproj", "-o", "out.html"], "bridge-unavailable")?;
        assert_eq!(fs::read(dir.path("out.html"))?, b"old");
        dir.fails(&["convert", "index.html", "-o", "o.ecproj"], "bridge-unavailable")?;
        dir.fails(&["export-lottie", "index.html", "-o", "o.json"], "bridge-unavailable")?;
        assert!(!dir.path("o.ecproj").exists() && !dir.path("o.json").exists());
    }
    dir.fails(&["convert", "p.ecproj", "-o", "p.ecproj"], "unsupported-conversion")?;
    dir.fails(&["convert", "index.html", "-o", "index.html"], "unsupported-conversion")?;
    dir.fails(&["convert", "index.html", "-o", "x.mp4"], "unsupported-conversion")
}

#[test]
fn renders_ecproj_v2_and_selects_comp_by_name_and_id() -> TestResult {
    let dir = Dir::new("ecproj-v2-comp")?;
    let ecproj = r#"{
        "schema": 2,
        "savedBy": "0.27.0",
        "activeComp": 100,
        "next_id": 500,
        "settings": { "bit_depth": "Bpc8", "linearize": false },
        "items": {
            "10": { "id": 10, "name": "Red", "kind": { "type": "Solid", "color": [1.0, 0.0, 0.0], "width": 64, "height": 48, "pixel_aspect": 1.0 } },
            "20": { "id": 20, "name": "Blue", "kind": { "type": "Solid", "color": [0.0, 0.0, 1.0], "width": 48, "height": 64, "pixel_aspect": 1.0 } },
            "100": {
                "id": 100, "name": "Red Comp",
                "kind": {
                    "type": "Comp", "width": 64, "height": 48, "pixel_aspect": 1.0,
                    "frame_rate": { "num": 24, "den": 1 }, "duration": 254016000000,
                    "background": [0.0, 0.0, 0.0], "work_area": [0, 254016000000],
                    "layers": [{
                        "id": 101, "name": "RedLayer", "source": { "type": "Solid", "item": 10 },
                        "start_time": 0, "in_point": 0, "out_point": 254016000000, "stretch": 100.0,
                        "switches": { "video": true, "audio": false, "effects": true },
                        "blend_mode": "Normal", "track_matte": null, "parent": null,
                        "props": {
                            "node": "Group", "uid": 102, "match": "layer", "name": "RedLayer", "enabled": true,
                            "children": [{
                                "node": "Group", "uid": 103, "match": "transform", "name": "Transform", "enabled": true,
                                "children": [
                                    { "node": "Prop", "uid": 104, "match": "anchor", "name": "Anchor", "value": { "t": "Vec3", "v": [32.0, 24.0, 0.0] } },
                                    { "node": "Prop", "uid": 105, "match": "position", "name": "Position", "value": { "t": "Vec3", "v": [32.0, 24.0, 0.0] } }
                                ]
                            }]
                        }
                    }]
                }
            },
            "200": {
                "id": 200, "name": "Blue Comp",
                "kind": {
                    "type": "Comp", "width": 48, "height": 64, "pixel_aspect": 1.0,
                    "frame_rate": { "num": 24, "den": 1 }, "duration": 254016000000,
                    "background": [0.0, 0.0, 0.0], "work_area": [0, 254016000000],
                    "layers": [{
                        "id": 201, "name": "BlueLayer", "source": { "type": "Solid", "item": 20 },
                        "start_time": 0, "in_point": 0, "out_point": 254016000000, "stretch": 100.0,
                        "switches": { "video": true, "audio": false, "effects": true },
                        "blend_mode": "Normal", "track_matte": null, "parent": null,
                        "props": {
                            "node": "Group", "uid": 202, "match": "layer", "name": "BlueLayer", "enabled": true,
                            "children": [{
                                "node": "Group", "uid": 203, "match": "transform", "name": "Transform", "enabled": true,
                                "children": [
                                    { "node": "Prop", "uid": 204, "match": "anchor", "name": "Anchor", "value": { "t": "Vec3", "v": [24.0, 32.0, 0.0] } },
                                    { "node": "Prop", "uid": 205, "match": "position", "name": "Position", "value": { "t": "Vec3", "v": [24.0, 32.0, 0.0] } }
                                ]
                            }]
                        }
                    }]
                }
            }
        }
    }"#;
    fs::write(dir.path("v2.ecproj"), ecproj)?;

    // Default active comp (100 = Red Comp, 64x48)
    dir.ok(&["render", "v2.ecproj", "-o", "red.png"])?;
    assert_red(&decode_image_bytes(&fs::read(dir.path("red.png"))?)?, 64, 48);

    // Select by exact name, case-insensitive name, and numeric ID
    dir.ok(&["render", "v2.ecproj", "--comp", "Blue Comp", "-o", "blue_name.png"])?;
    let blue = decode_image_bytes(&fs::read(dir.path("blue_name.png"))?)?;
    assert_eq!((blue.width, blue.height), (48, 64));
    let px = blue.get_pixel(24, 32);
    assert!(px[2] > 0.9 && px[0] < 0.05, "expected blue pixel, got {px:?}");

    dir.ok(&["render", "v2.ecproj", "--comp", "blue comp", "-o", "blue_ci.png"])?;
    dir.ok(&["render", "v2.ecproj", "--comp", "200", "-o", "blue_id.png"])?;
    assert_eq!(fs::read(dir.path("blue_name.png"))?, fs::read(dir.path("blue_ci.png"))?);
    assert_eq!(fs::read(dir.path("blue_name.png"))?, fs::read(dir.path("blue_id.png"))?);

    // Info, timeline, and snapshot accept --comp
    let info = dir.ok(&["info", "v2.ecproj", "--comp", "Blue Comp"])?;
    assert_eq!(info["name"], "Blue Comp");
    assert_eq!(info["width"], 48);
    let tl = dir.ok(&["timeline", "v2.ecproj", "--comp", "200"])?;
    assert_eq!(tl["comp"], "Blue Comp");
    dir.ok(&["snapshot", "v2.ecproj", "--comp", "Blue Comp", "--at", "0.5", "--no-end", "-o", "snaps"])?;

    // Unknown comp fails cleanly
    dir.fails(&["render", "v2.ecproj", "--comp", "NoSuchComp", "-o", "fail.png"], "invalid-ecproj")
}
