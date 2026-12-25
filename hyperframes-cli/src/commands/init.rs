use std::fs;
use std::io;
use std::ops::RangeInclusive;
use std::path::Path;

use hyperframes_server::HfError;
use serde_json::json;

use crate::cli::{InitArgs, Template};
use crate::output::{CmdResult, Report, usage_error};

const MCP_JSON: &str = include_str!("../../templates/mcp.json");

/// The engine does not read system fonts, so a project without its own would get a pixel font.
const FONTS: [(&str, &[u8]); 4] = [
    ("assets/fonts/Inter-Regular.ttf", include_bytes!("../../../assets/fonts/Inter-Regular.ttf")),
    ("assets/fonts/Inter-Medium.ttf", include_bytes!("../../../assets/fonts/Inter-Medium.ttf")),
    ("assets/fonts/Inter-SemiBold.ttf", include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")),
    ("assets/fonts/OFL-Inter.txt", include_bytes!("../../../assets/fonts/OFL-Inter.txt")),
];

/// How far positions may spread past the type scale, so that a landscape design still fills a portrait frame.
const MAX_SPREAD: f64 = 1.6;

/// What `render` accepts, so that every project can be rendered at its own rate.
const FPS: RangeInclusive<f64> = 1.0..=240.0;

/// One day. Longer than any film, and short enough that times keep their microseconds and frame counts fit in 32 bits.
const MAX_DURATION: f64 = 86_400.0;

/// The canvas on which the numbers of a layout are written, in the order of the values in a token.
const LAYOUTS: [(f64, f64); 3] = [(1920.0, 1080.0), (1080.0, 1080.0), (1080.0, 1920.0)];

/// Aspect ratios from which the wide layout, and below which the tall one, keeps type larger than the square one would.
const WIDE_FROM: f64 = 1.6;
const TALL_BELOW: f64 = 0.65;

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
    let fps = a.fps.unwrap_or(src.fps);
    if !FPS.contains(&fps) {
        return Err(usage_error(format!("--fps must be from {} to {}, not {fps}", FPS.start(), FPS.end())));
    }
    let duration = a.duration.unwrap_or(src.duration);
    if !(duration > 0.0 && duration <= MAX_DURATION) {
        return Err(usage_error(format!(
            "--duration must be above 0 and at most {MAX_DURATION} seconds, not {duration}"
        )));
    }
    // Scene times are rounded the same way, so the last scene ends exactly with the video.
    let duration = round(duration, 1e6);
    if duration * fps < 1.0 {
        return Err(usage_error(format!("--duration {duration} is shorter than one frame at {fps} fps")));
    }
    let target = Target {
        width: a.width.or(a.resolution.map(|r| r.width)).unwrap_or(src.width),
        height: a.height.or(a.resolution.map(|r| r.height)).unwrap_or(src.height),
        fps,
        duration,
    };

    let mut files = vec![
        ("index.html", fill(src.html, &src, &target)?.into_bytes()),
        ("frame.md", fill(src.frame_md, &src, &target)?.into_bytes()),
    ];
    if !a.no_mcp {
        files.push((".mcp.json", MCP_JSON.as_bytes().to_vec()));
    }
    refuse_conflicts(&a.dir, &files, a.force)?;

    let fonts = a.dir.join("assets/fonts");
    fs::create_dir_all(&fonts).map_err(|e| write_failed(&fonts, &e))?;
    // The user's own copy of a font stays, even with --force.
    files.extend(FONTS.iter().filter(|f| fs::symlink_metadata(a.dir.join(f.0)).is_err()).map(|f| (f.0, f.1.to_vec())));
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

fn write_failed(path: &Path, e: &io::Error) -> HfError {
    HfError::new("write-failed", format!("Cannot write {}: {e}", path.display()))
}

fn refuse_conflicts(dir: &Path, files: &[(&str, Vec<u8>)], force: bool) -> Result<(), HfError> {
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
    // Always refuse symlinks (even with --force), including symlinked target or intermediate parent dirs.
    let mut symlinks: Vec<&str> = Vec::new();
    if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
        symlinks.push(".");
    }
    for f in files.iter().map(|f| f.0) {
        let mut cur = dir.to_path_buf();
        let mut is_sym = false;
        for comp in Path::new(f).components() {
            cur.push(comp);
            if fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
                is_sym = true;
                break;
            }
        }
        if is_sym {
            symlinks.push(f);
        }
    }
    if !symlinks.is_empty() {
        return Err(HfError::new(
            "symlink-refused",
            format!("Refusing to overwrite symlink(s) in {}: {}", dir.display(), symlinks.join(", ")),
        )
        .with_hint("Remove the symlink(s) first or choose another directory"));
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

/// Replaces the `{{...}}` tokens. Pixels in them are those of a layout's canvas, seconds those of the template:
///
/// - `width`, `height`, `fps`, `duration`: the value of the project
/// - `x N`, `y N`: a position; `w N`, `h N`: a box size; `u N`: type, strokes, radii and travel.
///   `N` is one number for all layouts, or three: wide, square, tall. A position can be `A+B` or `A-B`:
///   `A` spreads with the frame, `B` scales with type, which keeps the lines of a headline together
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
    let layout = match width / height {
        ratio if ratio >= WIDE_FROM => 0,
        ratio if ratio < TALL_BELOW => 2,
        _ => 1,
    };
    let (base_width, base_height) = LAYOUTS[layout];
    let unit = (width / base_width).min(height / base_height);
    let spread_x = (width / base_width).min(unit * MAX_SPREAD);
    let spread_y = (height / base_height).min(unit * MAX_SPREAD);
    let stretch = target.duration / src.duration;
    let time = |expr: &str| -> Option<f64> {
        let (point, offset) = split_offset(expr)?;
        Some(round(point * stretch + offset * stretch.min(1.0), 1e6))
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
        (_, values @ ([_] | [_, _, _])) => {
            let (n, offset) = split_offset(values.get(layout).or(values.first())?)?;
            let px = match kind {
                "x" => width / 2.0 + (n - base_width / 2.0) * spread_x,
                "y" => height / 2.0 + (n - base_height / 2.0) * spread_y,
                "w" => n * spread_x,
                "h" => n * spread_y,
                "u" => n * unit,
                _ => return None,
            };
            round(px + offset * unit, 1e2)
        }
        _ => return None,
    };
    Some(number.to_string())
}

/// `A`, `A+B` or `A-B` as `(A, B)`.
fn split_offset(expr: &str) -> Option<(f64, f64)> {
    match expr.find(['+', '-']) {
        Some(i) => Some((expr.get(..i)?.parse().ok()?, expr.get(i..)?.parse().ok()?)),
        None => Some((expr.parse().ok()?, 0.0)),
    }
}

fn round(value: f64, steps: f64) -> f64 {
    (value * steps).round() / steps
}
