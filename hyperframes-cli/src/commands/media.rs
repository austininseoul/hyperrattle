use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hyperframes_bridge::{
    CompositionDocument, DiagnosticSeverity, ExportFormat, compile_html_to_project, compile_to_rattlefx, parse_html, project_to_html,
};
use hyperframes_server::HfError;
use hyperframes_server::render::{
    RenderRequest, contact_sheet, extension, format_name, is_still, is_video, render_frames, render_html, render_options, render_project,
    spread_times,
};
use hyperframes_server::store::{bridge_can_patch, resolve_html_path};
use rattlefx_engine::aep::import::{AepImportReport, import_aep as read_aep, import_aepx};
use rattlefx_engine::export::encode_png;
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::lottie::{export_comp_to_dotlottie, export_comp_to_lottie, import_dotlottie, import_lottie_json};
use rattlefx_engine::model::{LayerKind, Project};
use serde_json::json;

use crate::cli::*;
use crate::output::{CmdResult, Report, usage_error};

const DEFAULT_SNAPSHOT_COUNT: usize = 5;
const CONTACT_SHEET_MAX_SIDE: u32 = 2400;
const NO_ELEMENTS: &str = "This build's HTML bridge does not read HTML elements; the output shows an empty composition";

enum Source {
    Html(String),
    Ecproj(Box<Project>),
}

struct Input {
    path: PathBuf,
    /// Absolute, so that asset paths stay valid in a converted project.
    dir: PathBuf,
    source: Source,
}

impl Input {
    fn open(path: &Path) -> Result<Self, HfError> {
        let path = resolve_html_path(path)?;
        let ext = ext_of(&path);
        if !matches!(ext.as_str(), "html" | "htm" | "ecproj") {
            return Err(HfError::new("unsupported-input", format!("Cannot read {} as a composition", path.display()))
                .with_hint("Pass a project directory, an .html or an .ecproj file"));
        }
        let text = read_text(&path)?;
        let source = if ext == "ecproj" {
            Source::Ecproj(Box::new(Project::load_ecproj_str(&text).map_err(|e| HfError::new("invalid-ecproj", e))?))
        } else {
            Source::Html(text)
        };
        let absolute = fs::canonicalize(&path).map_err(|e| io_error(&path, &e))?;
        let dir = absolute.parent().unwrap_or(Path::new("/")).to_path_buf();
        Ok(Self { path, dir, source })
    }

    fn project(&self) -> Result<Project, HfError> {
        match &self.source {
            Source::Html(html) => Ok(compile_html_to_project(html, Some(&self.dir))?.1),
            Source::Ecproj(project) => Ok(project.as_ref().clone()),
        }
    }

    fn is_unread_html(&self) -> bool {
        matches!(self.source, Source::Html(_)) && !bridge_can_patch()
    }

    /// The project directory's name for an index.html, else the file's own.
    fn name(&self) -> String {
        let stem = self.path.file_stem().unwrap_or_default();
        let name = if stem == "index" { self.dir.file_name().unwrap_or(stem) } else { stem };
        name.to_string_lossy().into_owned()
    }

    fn project_dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new(""))
    }
}

pub fn render(a: &RenderArgs) -> CmdResult {
    let (format, output) = render_target(a.format.as_deref(), a.output.as_deref())?;
    let mut req = RenderRequest::new(format);
    req.options = render_options(a.quality.scale, &a.quality.quality, &a.quality.backend)?;
    (req.time, req.start, req.end, req.fps) = (a.time, a.start, a.end, a.fps);
    if format == ExportFormat::Lottie && [a.time, a.start, a.end, a.fps].iter().any(Option::is_some) {
        return Err(usage_error("Lottie holds the whole composition; --time, --start, --end and --fps do not apply"));
    }
    if is_still(format) && a.fps.is_some() {
        return Err(usage_error("--fps applies to video formats only"));
    }

    let started = Instant::now();
    let input = Input::open(&a.path)?;
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    if format == ExportFormat::Lottie {
        require_readable(&input)?;
    }
    let output = output.unwrap_or_else(|| input.project_dir().join(format!("{}.{}", input.name(), extension(format))));
    check_target(&input, &output)?;

    let mut out = match &input.source {
        Source::Html(html) => render_html(html, Some(&input.dir), &req)?,
        Source::Ecproj(project) => {
            let mut out = render_project(project, &req)?;
            out.timings.parse_ms = load_ms;
            out.timings.total_ms += load_ms;
            out
        }
    };
    if format == ExportFormat::Lottie && ext_of(&output) == "json" {
        let project = input.project()?;
        out.bytes = export_comp_to_lottie(project.active_comp().ok_or_else(no_comp)?, Some(&project)).json.into_bytes();
    }
    if input.is_unread_html() {
        out.warnings.push(NO_ELEMENTS.to_string());
    }
    write_file(&output, &out.bytes)?;

    let t = &out.timings;
    let mut text = format!("Rendered {}\n  {}x{}", output.display(), out.width, out.height);
    if is_video(format) {
        text += &format!(", {} frames at {} fps", out.frames, out.fps);
    }
    text += &format!(
        ", {}\n  parse {:.1} ms, compile {:.1} ms, render {:.1} ms, encode {:.1} ms, total {:.1} ms",
        size_text(out.bytes.len()),
        t.parse_ms,
        t.compile_ms,
        t.render_ms,
        t.encode_ms,
        t.total_ms
    );
    if is_video(format) {
        text += &format!(" ({:.1} fps)", t.fps_achieved);
    }
    Ok(Report::new(
        json!({
            "output": output.display().to_string(),
            "format": format_name(format),
            "width": out.width,
            "height": out.height,
            "frames": out.frames,
            "fps": out.fps,
            "bytes": out.bytes.len(),
            "timings": out.timings,
            "warnings": out.warnings,
        }),
        with_warnings(text, &out.warnings),
    ))
}

pub fn snapshot(a: &SnapshotArgs) -> CmdResult {
    let options = render_options(a.quality.scale, &a.quality.quality, &a.quality.backend)?;
    if let Some(sheet) = &a.contact_sheet
        && ext_of(sheet) != "png"
    {
        return Err(usage_error(format!("The contact sheet is a PNG file, not {}", sheet.display())));
    }
    let input = Input::open(&a.path)?;
    let project = input.project()?;
    let comp = project.active_comp().ok_or_else(no_comp)?;
    let mut times = if a.at.is_empty() { spread_times(a.count.map_or(DEFAULT_SNAPSHOT_COUNT, |n| n as usize), comp.duration) } else { a.at.clone() };
    times.sort_by(f64::total_cmp);
    times.dedup();

    let out_dir = a.out_dir.clone().unwrap_or_else(|| input.project_dir().join("snapshots"));
    let sheet_path = a.contact_sheet.clone().unwrap_or_else(|| out_dir.join("contact-sheet.png"));
    // The index orders the names and separates times that round to the same millisecond.
    let digits = times.len().to_string().len().max(3);
    let paths: Vec<PathBuf> = times.iter().enumerate().map(|(i, t)| out_dir.join(format!("frame-{i:0digits$}-{t:.3}s.png"))).collect();
    if paths.contains(&sheet_path) {
        return Err(usage_error(format!("The contact sheet would replace the frame {}", sheet_path.display())));
    }
    for path in paths.iter().chain([&sheet_path]) {
        check_target(&input, path)?;
    }

    let started = Instant::now();
    let images = render_frames(&project, &times, &options)?;
    let render_ms = started.elapsed().as_secs_f64() * 1000.0;
    let (sheet, sheet_w, sheet_h) = contact_sheet(&images, &times, CONTACT_SHEET_MAX_SIDE)?;
    let pngs = images.iter().map(encode_png).collect::<Result<Vec<_>, _>>().map_err(encode_error)?;

    let mut frames = Vec::with_capacity(pngs.len());
    for (((path, png), image), time) in paths.iter().zip(&pngs).zip(&images).zip(&times) {
        write_file(path, png)?;
        let path = path.display().to_string();
        frames.push(json!({ "time": time, "path": path, "width": image.width, "height": image.height }));
    }
    write_file(&sheet_path, &sheet)?;
    if input.is_unread_html() {
        // The JSON payload of this command has no place for warnings.
        eprintln!("warning: {NO_ELEMENTS}");
    }

    let text = format!(
        "Wrote {} frames to {}\n  contact sheet {} ({sheet_w}x{sheet_h})\n  render {render_ms:.1} ms",
        frames.len(),
        out_dir.display(),
        sheet_path.display()
    );
    Ok(Report::new(
        json!({
            "outDir": out_dir.display().to_string(),
            "frames": frames,
            "contactSheet": { "path": sheet_path.display().to_string(), "width": sheet_w, "height": sheet_h },
            "renderMs": render_ms,
        }),
        text,
    ))
}

pub fn export_lottie(a: &ExportLottieArgs) -> CmdResult {
    let ext = ext_of(&a.output);
    if !matches!(ext.as_str(), "json" | "lottie") {
        return Err(HfError::new("unsupported-output", format!("Cannot write Lottie to {}", a.output.display()))
            .with_hint("Use a .json or .lottie output file"));
    }
    let input = Input::open(&a.path)?;
    require_readable(&input)?;
    check_target(&input, &a.output)?;
    let project = input.project()?;
    let comp = project.active_comp().ok_or_else(no_comp)?;
    let (bytes, warnings) = if ext == "json" {
        let report = export_comp_to_lottie(comp, Some(&project));
        (report.json.into_bytes(), report.warnings)
    } else {
        export_comp_to_dotlottie(comp, Some(&project)).map_err(encode_error)?
    };
    write_file(&a.output, &bytes)?;
    let text = format!("Exported {} ({})", a.output.display(), size_text(bytes.len()));
    Ok(Report::new(json!({ "output": a.output.display().to_string(), "bytes": bytes.len(), "warnings": warnings }), with_warnings(text, &warnings)))
}

pub fn import_lottie(a: &ConvertArgs) -> CmdResult {
    let ext = ext_of(&a.input);
    check_conversion(a, &["json", "lottie"], &["html", "ecproj"])?;
    let invalid = |e| HfError::new("invalid-lottie", e);
    let mut project = Project::new(a.input.file_stem().unwrap_or_default().to_string_lossy());
    let report = if ext == "lottie" {
        import_dotlottie(&read_bytes(&a.input)?, project.next_uid).map_err(invalid)?
    } else {
        import_lottie_json(&read_text(&a.input)?, project.next_uid).map_err(invalid)?
    };
    // The engine reads any JSON object as an animation with defaults.
    if report.comp.layers.is_empty() {
        return Err(HfError::new("nothing-imported", format!("{} has no Lottie layers", a.input.display())));
    }
    for comp in report.precomps {
        project.add_comp(comp);
    }
    project.active_comp_id = Some(project.add_comp(report.comp));

    let mut warnings = report.warnings;
    for layer in project.comps().flat_map(|c| &c.layers) {
        // The engine keeps image layers but not their images, and does not say so.
        if layer.kind == LayerKind::Footage && layer.source_id.is_none_or(|id| project.item_by_id(id).is_none()) {
            warnings.push(format!("Layer '{}': its image was not imported", layer.name));
        }
    }
    write_project(a, &project, warnings)
}

pub fn import_aep(a: &ConvertArgs) -> CmdResult {
    let ext = ext_of(&a.input);
    check_conversion(a, &["aep", "aepx"], &["html", "ecproj"])?;
    let report = if ext == "aepx" { import_aepx(&read_text(&a.input)?) } else { read_aep(&read_bytes(&a.input)?) };
    let AepImportReport { project, unmapped_effects, mut warnings, .. } = report.map_err(|e| HfError::new("invalid-aep", e))?;
    if project.active_comp().is_none() {
        return Err(HfError::new("nothing-imported", format!("{} has no compositions", a.input.display())));
    }
    warnings.extend(unmapped_effects.iter().map(|e| format!("Effect '{e}' has no equivalent and was not imported")));
    write_project(a, &project, warnings)
}

pub fn convert(a: &ConvertArgs) -> CmdResult {
    let input_path = resolve_html_path(&a.input)?;
    let a = &ConvertArgs { input: input_path, output: a.output.clone() };
    let targets: &[&str] = if ext_of(&a.input) == "ecproj" { &["html"] } else { &["ecproj"] };
    check_conversion(a, &["html", "htm", "ecproj"], targets)?;
    let input = Input::open(&a.input)?;
    require_readable(&input)?;
    match &input.source {
        Source::Ecproj(project) => write_project(a, project, Vec::new()),
        Source::Html(html) => {
            let (doc, project) = compile_html_to_project(html, Some(&input.dir))?;
            let layers = active_layers(&project);
            if layers == 0 && !doc.elements.is_empty() {
                return Err(lost_layers(doc.elements.len(), layers));
            }
            write_project(a, &project, diagnostics(&doc))
        }
    }
}

/// The format and, if given, the output file of a render. They must agree.
fn render_target(format: Option<&str>, output: Option<&Path>) -> Result<(ExportFormat, Option<PathBuf>), HfError> {
    let explicit = format
        .map(|name| {
            ExportFormat::parse(name).ok_or_else(|| {
                HfError::new("invalid-format", format!("Unknown format '{name}'"))
                    .with_hint("Use h264, hevc, av1, prores, webm, gif, exr, png, jpeg or lottie")
            })
        })
        .transpose()?;
    let ext = output.map(ext_of).unwrap_or_default();
    let format = match explicit {
        Some(format) => format,
        None if ext.is_empty() => ExportFormat::Mp4H264,
        None => ExportFormat::parse(&ext).filter(|f| extension_fits(*f, &ext)).ok_or_else(|| {
            HfError::new("unsupported-output", format!("No render format writes .{ext} files"))
                .with_hint("Use mp4, mov, webm, gif, exr, png, jpg or lottie; `export-lottie` writes .json")
        })?,
    };
    if matches!(format, ExportFormat::Html | ExportFormat::Ecproj) {
        return Err(HfError::new("invalid-format", "render writes video, image and Lottie files")
            .with_hint("Use `hyperframes convert <in> -o <out>` for .html and .ecproj"));
    }
    if !ext.is_empty() && !extension_fits(format, &ext) {
        return Err(HfError::new("format-mismatch", format!("The requested format does not go into a .{ext} file"))
            .with_hint(format!("Name the output *.{} or change --format", extension(format))));
    }
    Ok((format, output.map(Path::to_path_buf)))
}

fn extension_fits(format: ExportFormat, ext: &str) -> bool {
    ext == extension(format) || matches!((format, ext), (ExportFormat::Jpeg, "jpeg") | (ExportFormat::Lottie, "json"))
}

fn check_conversion(a: &ConvertArgs, inputs: &[&str], outputs: &[&str]) -> Result<(), HfError> {
    let (from, to) = (ext_of(&a.input), ext_of(&a.output));
    if !inputs.contains(&from.as_str()) || !outputs.contains(&to.as_str()) {
        return Err(HfError::new("unsupported-conversion", format!("Cannot convert '.{from}' to '.{to}' here")).with_hint(format!(
            "Input: .{}; output: .{}",
            inputs.join(" or ."),
            outputs.join(" or .")
        )));
    }
    if same_file(&a.input, &a.output) {
        return Err(overwrites_source(&a.output));
    }
    check_not_dir(&a.output)
}

/// Refuses, before any slow work, to replace the input or media that the composition uses.
fn check_target(input: &Input, output: &Path) -> Result<(), HfError> {
    check_not_dir(output)?;
    if !output.exists() {
        return Ok(());
    }
    let project = input.project()?;
    let sources = project.protected_source_paths();
    if same_file(&input.path, output) || sources.iter().any(|s| same_file(s, output)) {
        return Err(overwrites_source(output));
    }
    Ok(())
}

fn check_not_dir(output: &Path) -> Result<(), HfError> {
    if output.is_dir() {
        return Err(HfError::new("invalid-output", format!("{} is a directory", output.display())).with_hint("Name a file"));
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn overwrites_source(output: &Path) -> HfError {
    HfError::new("overwrites-source", format!("{} is a source file; it was not replaced", output.display())).with_hint("Choose another output file")
}

/// Writes the project in the format of the output extension, or fails if HTML would lose layers.
fn write_project(a: &ConvertArgs, project: &Project, mut warnings: Vec<String>) -> CmdResult {
    let text = if ext_of(&a.output) == "ecproj" {
        project.save_ecproj_str().map_err(encode_error)?
    } else {
        let comp = project.active_comp().ok_or_else(no_comp)?;
        let html = project_to_html(project, None)?;
        let doc = parse_html(&html, a.output.parent())?;
        let expected = comp.layers.len();
        // One element may compile to several layers and a background layer has no element, so
        // either count may confirm the result.
        let kept = if doc.elements.is_empty() { 0 } else { doc.elements.len().max(active_layers(&compile_to_rattlefx(&doc)?)) };
        if kept < expected {
            return Err(lost_layers(expected, kept));
        }
        warnings.extend(diagnostics(&doc));
        html
    };
    write_file(&a.output, text.as_bytes())?;
    let summary = format!("Converted {} to {} ({})", a.input.display(), a.output.display(), size_text(text.len()));
    Ok(Report::new(
        json!({
            "input": a.input.display().to_string(),
            "output": a.output.display().to_string(),
            "bytes": text.len(),
            "warnings": warnings,
        }),
        with_warnings(summary, &warnings),
    ))
}

fn active_layers(project: &Project) -> usize {
    project.active_comp().map_or(0, |c| c.layers.len())
}

fn diagnostics(doc: &CompositionDocument) -> Vec<String> {
    doc.diagnostics.iter().filter(|d| d.severity != DiagnosticSeverity::Info).map(|d| d.message.clone()).collect()
}

fn lost_layers(expected: usize, kept: usize) -> HfError {
    let message = format!("The conversion keeps {kept} of {expected} layers; nothing was written");
    if bridge_can_patch() {
        HfError::new("conversion-loss", message)
    } else {
        HfError::new("bridge-unavailable", message).with_hint("This build's HTML bridge cannot write layers; use .ecproj")
    }
}

/// Data exports of HTML that the bridge cannot read would be empty files.
fn require_readable(input: &Input) -> Result<(), HfError> {
    if input.is_unread_html() {
        return Err(HfError::new("bridge-unavailable", "This build's HTML bridge does not read HTML elements")
            .with_hint("Use a build with the full hyperframes-bridge, or an .ecproj input"));
    }
    Ok(())
}

fn ext_of(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, HfError> {
    fs::read(path).map_err(|e| io_error(path, &e))
}

fn read_text(path: &Path) -> Result<String, HfError> {
    fs::read_to_string(path).map_err(|e| io_error(path, &e))
}

fn io_error(path: &Path, e: &std::io::Error) -> HfError {
    let code = if e.kind() == std::io::ErrorKind::NotFound { "not-found" } else { "io-error" };
    HfError::new(code, format!("Cannot open {}: {e}", path.display()))
}

/// Atomic, and creates missing parent directories.
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), HfError> {
    IoPolicy::unrestricted().write_bytes(path, bytes).map(|_| ()).map_err(|e| HfError::new("io-error", e))
}

fn encode_error(message: String) -> HfError {
    HfError::new("encode-error", message)
}

fn no_comp() -> HfError {
    HfError::new("no-comp", "The project has no active composition")
}

fn size_text(bytes: usize) -> String {
    if bytes < 1 << 20 { format!("{:.1} KiB", bytes as f64 / 1024.0) } else { format!("{:.1} MiB", bytes as f64 / f64::from(1 << 20)) }
}

fn with_warnings(mut text: String, warnings: &[String]) -> String {
    for w in warnings {
        text += &format!("\nwarning: {w}");
    }
    text
}
