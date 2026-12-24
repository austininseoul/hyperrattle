use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use hyperframes_bridge::HfEffectSpec;
use rattlefx_engine::effects::{EffectParamKind, effect_catalog};
use serde_json::Value;

type Outcome = Result<(), Box<dyn Error>>;

const TEMPLATES: [&str; 5] = ["launch", "vertical", "vfx-3d", "chart", "blank"];

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Result<Self, Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("hf-init-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir)?;
        Ok(Self(fs::canonicalize(dir)?))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn init(dir: &Path, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(env!("CARGO_BIN_EXE_hyperframes")).args(["--json", "init"]).arg(dir).args(args).output()?)
}

fn init_ok(dir: &Path, args: &[&str]) -> Result<Value, Box<dyn Error>> {
    let out = init(dir, args)?;
    let json: Value = serde_json::from_slice(&out.stdout)?;
    assert!(out.status.success(), "{args:?}: {json}");
    Ok(json)
}

/// Every value of `name="..."` or `name='...'`, in document order.
fn attributes<'a>(html: &'a str, name: &str, quote: char) -> Vec<&'a str> {
    html.split(&format!(" {name}={quote}")).skip(1).filter_map(|s| s.split(quote).next()).collect()
}

fn numbers(html: &str, name: &str) -> Result<Vec<f64>, Box<dyn Error>> {
    attributes(html, name, '"').into_iter().map(|v| Ok(v.parse()?)).collect()
}

#[test]
fn every_template_fills_its_duration_and_uses_real_effects() -> Outcome {
    let tmp = Dir::new("templates")?;
    let overrides: [&[&str]; 3] = [
        &[],
        &["--width", "1080", "--height", "1920", "--fps", "29.97", "--duration", "33.3"],
        &["--width", "640", "--height", "360", "--duration", "1"],
    ];
    for template in TEMPLATES {
        for (i, extra) in overrides.iter().enumerate() {
            let dir = tmp.0.join(format!("{template}-{i}"));
            let mut args = vec!["--template", template];
            args.extend_from_slice(extra);
            let json = init_ok(&dir, &args)?;
            let html = fs::read_to_string(dir.join("index.html"))?;
            let brief = fs::read_to_string(dir.join("frame.md"))?;
            let case = format!("{template} {extra:?}");

            let duration = json["duration"].as_f64().ok_or("duration")?;
            let starts = numbers(&html, "data-start")?;
            let lengths = numbers(&html, "data-duration")?;
            let tracks = numbers(&html, "data-track-index")?;
            assert_eq!(lengths[0], duration, "{case}");
            assert_eq!(numbers(&html, "data-width")?, [json["width"].as_f64().ok_or("width")?], "{case}");
            assert_eq!(numbers(&html, "data-fps")?, [json["fps"].as_f64().ok_or("fps")?], "{case}");
            assert_eq!(starts.len(), tracks.len() + 1, "{case}");

            let mut clips: Vec<(f64, f64, f64)> = starts[1..]
                .iter()
                .zip(&lengths[1..])
                .zip(&tracks)
                .map(|((start, length), track)| (*track, *start, start + length))
                .collect();
            clips.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in clips.windows(2) {
                assert!(pair[0].0 != pair[1].0 || pair[0].2 <= pair[1].1 + 2e-6, "{case}: overlap {pair:?}");
            }
            // Track 1 carries the headline of every scene.
            let mut covered = 0.0;
            for clip in clips.iter().filter(|c| c.0 == 1.0) {
                assert!((clip.1 - covered).abs() < 2e-6 && clip.2 > clip.1, "{case}: gap at {covered}");
                covered = clip.2;
            }
            assert!((covered - duration).abs() < 2e-6, "{case}: ends at {covered}");
            assert!(clips.iter().all(|c| c.2 <= duration + 2e-6), "{case}");

            let mut ids = attributes(&html, "id", '"');
            for target in html.split("(\"#").skip(1).filter_map(|s| s.split('"').next()) {
                assert!(ids.contains(&target), "{case}: tween of missing #{target}");
            }
            let count = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), count, "{case}: duplicate id");

            let root = html.split(":root {").nth(1).and_then(|s| s.split('}').next()).ok_or(":root")?;
            for color in root.split(';').filter_map(|d| d.split_once(':')).map(|d| d.1.trim()) {
                assert!(brief.contains(color), "{case}: {color} is not in frame.md");
            }
            check_effects(&html, &case)?;
        }
    }
    Ok(())
}

#[test]
fn type_stays_legible_and_headlines_keep_their_leading_at_every_aspect_ratio() -> Outcome {
    let tmp = Dir::new("type")?;
    let sizes = [(1920, 1080), (1080, 1920), (1080, 1080), (1080, 1350), (1440, 1080), (1700, 1080), (700, 1080)];
    let headlines = [("hook-a", "hook-b"), ("ask-a", "ask-b"), ("open-a", "open-b"), ("close-a", "close-b")];
    for template in TEMPLATES {
        for (width, height) in sizes {
            let case = format!("{template}-{width}x{height}");
            let dir = tmp.0.join(&case);
            init_ok(&dir, &["--template", template, "--width", &width.to_string(), "--height", &height.to_string()])?;
            let html = fs::read_to_string(dir.join("index.html"))?;
            let least = 0.035 * f64::from(width.min(height));
            for size in html.split("font-size: ").skip(1).filter_map(|s| s.split("px").next()) {
                assert!(size.parse::<f64>()? >= least, "{case}: {size}px is below {least}px");
            }
            for (first, second) in headlines.into_iter().filter(|h| html.contains(&format!("#{} {{", h.0))) {
                let gap = css(&html, second, "top")? - css(&html, first, "top")?;
                let leading = gap / css(&html, first, "font-size")?;
                assert!((0.99..1.2).contains(&leading), "{case}: {second} is {leading} lines below {first}");
            }
        }
    }
    Ok(())
}

fn css(html: &str, id: &str, property: &str) -> Result<f64, Box<dyn Error>> {
    let rule = html.split(&format!("#{id} {{")).nth(1).and_then(|s| s.split('}').next()).ok_or("rule")?;
    let value = rule.split(&format!(" {property}: ")).nth(1).and_then(|s| s.split("px").next()).ok_or("property")?;
    Ok(value.parse()?)
}

fn check_effects(html: &str, case: &str) -> Outcome {
    for json in attributes(html, "data-fx", '\'') {
        for fx in serde_json::from_str::<Vec<HfEffectSpec>>(json)? {
            let spec = effect_catalog()
                .iter()
                .find(|s| s.id == fx.effect_id)
                .ok_or_else(|| format!("{case}: no effect {}", fx.effect_id))?;
            for (id, value) in &fx.params {
                let name = format!("{case}: {}.{id}", fx.effect_id);
                let param = spec.params.iter().find(|p| p.id == *id).ok_or_else(|| name.clone())?;
                if param.kind == EffectParamKind::Checkbox {
                    assert!(value.is_boolean(), "{name}");
                } else {
                    let n = value.as_f64().ok_or_else(|| name.clone())?;
                    assert!(param.min.is_none_or(|m| n >= m) && param.max.is_none_or(|m| n <= m), "{name} = {n}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn templates_have_no_lint_errors_and_mcp_config_resolves_in_the_project() -> Outcome {
    let tmp = Dir::new("lint")?;
    for template in TEMPLATES {
        let dir = tmp.0.join(template);
        let json = init_ok(&dir, &["--template", template])?;
        for file in json["files"].as_array().ok_or("files")?.iter().filter_map(Value::as_str) {
            assert!(fs::metadata(dir.join(file))?.len() > 0, "{template}: {file}");
        }
        let html = fs::read_to_string(dir.join("index.html"))?;
        let report = hyperframes_server::lint::lint(&html, Some(&dir));
        assert_eq!(report.error_count, 0, "{template}: {:?}", report.findings);

        let config: Value = serde_json::from_slice(&fs::read(dir.join(".mcp.json"))?)?;
        let args = config["mcpServers"]["hyperframes"]["args"].as_array().ok_or("args")?;
        let args: Vec<&str> = args.iter().filter_map(Value::as_str).collect();
        assert_eq!(args, ["mcp", "--project", ".", "--read-root", ".", "--write-root", "."]);
    }
    Ok(())
}

#[test]
fn conflicts_fail_before_anything_is_written() -> Outcome {
    let tmp = Dir::new("conflicts")?;
    fs::write(tmp.0.join("notes.txt"), "mine")?;
    fs::write(tmp.0.join("frame.md"), "my brand")?;
    fs::write(tmp.0.join(".mcp.json"), "{}")?;

    let out = init(&tmp.0, &[])?;
    let json: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json["error"]["code"], "already-exists");
    let message = json["error"]["message"].as_str().ok_or("message")?;
    assert!(message.ends_with("already has frame.md, .mcp.json"), "{message}");
    assert_eq!(fs::read_to_string(tmp.0.join("frame.md"))?, "my brand");
    assert_eq!(fs::read_dir(&tmp.0)?.count(), 3);

    init_ok(&tmp.0, &["--force", "--no-mcp"])?;
    assert!(fs::read_to_string(tmp.0.join("frame.md"))?.starts_with("---\n"));
    assert_eq!(fs::read_to_string(tmp.0.join(".mcp.json"))?, "{}");
    assert_eq!(fs::read_to_string(tmp.0.join("notes.txt"))?, "mine");
    Ok(())
}

#[test]
fn bad_numbers_are_usage_errors() -> Outcome {
    let tmp = Dir::new("usage")?;
    let dir = tmp.0.join("project");
    for bad in [
        "--fps=0", "--fps=0.5", "--fps=241", "--fps=-24", "--fps=NaN", "--duration=inf", "--duration=1e308",
        "--duration=86401", "--duration=0", "--duration=0.001", "--width=0",
    ] {
        let out = init(&dir, &[bad])?;
        let json: Value = serde_json::from_slice(&out.stdout)?;
        assert_eq!(out.status.code(), Some(2), "{bad}");
        assert_eq!(json["error"]["code"], "usage_error", "{bad}");
        assert!(!dir.exists(), "{bad}");
    }
    Ok(())
}
