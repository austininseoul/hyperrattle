use std::fs;
use std::io;
use std::path::Path;

use hyperframes_server::HfError;
use serde_json::json;

use crate::cli::{InitArgs, Template};
use crate::output::{CmdResult, Report, usage_error};

const MCP_JSON: &str = include_str!("../../templates/mcp.json");
const KEEP: &str = "assets/.gitkeep";

/// How far positions may spread past the type scale, so that a landscape design still fills a portrait frame.
const MAX_SPREAD: f64 = 1.6;

/// A template and the size, rate and length its numbers are written for.
struct Source {
    name: &'static str,
    html: &'static str,
    frame_md: &'static str,
    width: u32,
    height: u32,
    fps: f64,
    duration: f64,
}

macro_rules! source {
    ($name:literal, $width:literal x $height:literal, $duration:literal s) => {
        Source {
            name: $name,
            html: include_str!(concat!("../../templates/", $name, ".html")),
            frame_md: include_str!(concat!("../../templates/", $name, ".frame.md")),
            width: $width,
            height: $height,
            fps: 30.0,
            duration: $duration,
        }
    };
}

fn source(template: Template) -> Source {
    match template {
        Template::Launch => source!("launch", 1920 x 1080, 12.0 s),
        Template::Vertical => source!("vertical", 1080 x 1920, 10.0 s),
        Template::Vfx3d => source!("vfx-3d", 1920 x 1080, 10.0 s),
        Template::Chart => source!("chart", 1920 x 1080, 10.0 s),
        Template::Blank => source!("blank", 1920 x 1080, 5.0 s),
    }
}

pub fn run(a: &InitArgs) -> CmdResult {
    let src = source(a.template);
    let fps = positive("--fps", a.fps.unwrap_or(src.fps))?;
    // Scene times are rounded the same way, so the last scene ends exactly with the video.
    let duration = round(positive("--duration", a.duration.unwrap_or(src.duration))?, 1e6);
    if duration * fps < 1.0 {
        return Err(usage_error(format!("--duration {duration} is shorter than one frame at {fps} fps")));
    }
    let target =
        Target { width: a.width.unwrap_or(src.width), height: a.height.unwrap_or(src.height), fps, duration };

    let mut files = vec![
        ("index.html", fill(src.html, &src, &target)?),
        ("frame.md", fill(src.frame_md, &src, &target)?),
    ];
    if !a.no_mcp {
        files.push((".mcp.json", MCP_JSON.to_string()));
    }
    refuse_conflicts(&a.dir, &files, a.force)?;

    let assets = a.dir.join("assets");
    fs::create_dir_all(&assets).map_err(|e| write_failed(&assets, &e))?;
    if fs::symlink_metadata(a.dir.join(KEEP)).is_err() {
        files.push((KEEP, String::new()));
    }
    for (name, content) in &files {
        let path = a.dir.join(name);
        fs::write(&path, content).map_err(|e| write_failed(&path, &e))?;
    }

    let dir = fs::canonicalize(&a.dir).map_err(|e| write_failed(&a.dir, &e))?.display().to_string();
    let names: Vec<&str> = files.iter().map(|f| f.0).collect();
    let Target { width, height, .. } = target;
    let text = format!(
        "Created {} project in {dir}: {width}x{height}, {fps} fps, {duration} s\n  {}\nNext: hyperframes preview {}",
        src.name,
        names.join("\n  "),
        a.dir.display(),
    );
    Ok(Report::new(
        json!({
            "dir": dir,
            "template": src.name,
            "width": width,
            "height": height,
            "fps": fps,
            "duration": duration,
            "files": names,
        }),
        text,
    ))
}

fn positive(flag: &str, value: f64) -> Result<f64, HfError> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(usage_error(format!("{flag} must be a finite number above 0, not {value}")))
    }
}

fn write_failed(path: &Path, e: &io::Error) -> HfError {
    HfError::new("write-failed", format!("Cannot write {}: {e}", path.display()))
}

fn refuse_conflicts(dir: &Path, files: &[(&str, String)], force: bool) -> Result<(), HfError> {
    if dir.exists() && !dir.is_dir() {
        return Err(HfError::new("not-a-directory", format!("{} is not a directory", dir.display())));
    }
    // --force replaces files, never a directory by a file or the reverse.
    let assets = dir.join("assets");
    let mut blocked: Vec<&str> = files.iter().map(|f| f.0).filter(|f| dir.join(f).is_dir()).collect();
    if fs::symlink_metadata(&assets).is_ok() && !assets.is_dir() {
        blocked.push("assets");
    }
    if !blocked.is_empty() {
        return Err(HfError::new(
            "file-type-conflict",
            format!("Wrong file type (file or directory) in {}: {}", dir.display(), blocked.join(", ")),
        )
        .with_hint("Move them away or choose another directory"));
    }
    if force {
        return Ok(());
    }
    // symlink_metadata also sees a dangling link, which fs::write would follow.
    let existing: Vec<&str> =
        files.iter().map(|f| f.0).filter(|f| fs::symlink_metadata(dir.join(f)).is_ok()).collect();
    if existing.is_empty() {
        return Ok(());
    }
    let hint = if existing == [".mcp.json"] {
        "Pass --no-mcp to keep it, or --force to overwrite it"
    } else {
        "Pass --force to overwrite them, or choose another directory"
    };
    Err(HfError::new("already-exists", format!("{} already has {}", dir.display(), existing.join(", ")))
        .with_hint(hint))
}

struct Target {
    width: u32,
    height: u32,
    fps: f64,
    duration: f64,
}

/// Replaces the `{{...}}` tokens. Numbers in them are in the template's own pixels and seconds:
///
/// - `width`, `height`, `fps`, `duration`: the value of the project
/// - `x N`, `y N`: a position; `w N`, `h N`: a box size; `u N`: type, strokes, radii and travel
/// - `t E`: a time; `len E E`: the time between two. `E` is `A`, `A+B` or `A-B`: `A` is a point of the
///   story and follows the duration, `B` is a move and only gets shorter, so a long video holds longer
///   instead of moving in slow motion.
fn fill(template: &str, src: &Source, target: &Target) -> Result<String, HfError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once("{{") {
        let (token, tail) = after.split_once("}}").ok_or_else(|| bad_token(after))?;
        out.push_str(before);
        out.push_str(&value(token, src, target).ok_or_else(|| bad_token(token))?);
        rest = tail;
    }
    out.push_str(rest);
    Ok(out)
}

fn bad_token(token: &str) -> HfError {
    let token: String = token.chars().take(40).collect();
    HfError::new("template-invalid", format!("Built-in template has a bad token: {token}"))
}

fn value(token: &str, src: &Source, target: &Target) -> Option<String> {
    let (width, height) = (f64::from(target.width), f64::from(target.height));
    let (src_width, src_height) = (f64::from(src.width), f64::from(src.height));
    let unit = (width / src_width).min(height / src_height);
    let spread_x = (width / src_width).min(unit * MAX_SPREAD);
    let spread_y = (height / src_height).min(unit * MAX_SPREAD);
    let stretch = target.duration / src.duration;
    let time = |expr: &str| -> Option<f64> {
        let (point, offset) = match expr.find(['+', '-']) {
            Some(i) => (expr.get(..i)?, expr.get(i..)?.parse::<f64>().ok()?),
            None => (expr, 0.0),
        };
        Some(round(point.parse::<f64>().ok()? * stretch + offset * stretch.min(1.0), 1e6))
    };

    let mut parts = token.split_whitespace();
    let kind = parts.next()?;
    let args: Vec<&str> = parts.collect();
    let number = match (kind, args.as_slice()) {
        ("width", []) => width,
        ("height", []) => height,
        ("fps", []) => target.fps,
        ("duration", []) => target.duration,
        ("t", [at]) => time(at)?,
        ("len", [from, to]) => round(time(to)? - time(from)?, 1e6),
        (_, [n]) => {
            let n: f64 = n.parse().ok()?;
            let px = match kind {
                "x" => width / 2.0 + (n - src_width / 2.0) * spread_x,
                "y" => height / 2.0 + (n - src_height / 2.0) * spread_y,
                "w" => n * spread_x,
                "h" => n * spread_y,
                "u" => n * unit,
                _ => return None,
            };
            round(px, 1e2)
        }
        _ => return None,
    };
    Some(number.to_string())
}

fn round(value: f64, steps: f64) -> f64 {
    (value * steps).round() / steps
}
