use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hyperframes_bridge::{
    CompositionDocument, DiagnosticSeverity, ExportFormat, compile_html_to_project, compile_to_rattlefx, parse_html, project_to_html,
};
use hyperframes_server::HfError;
use hyperframes_server::guard::write_output;
use hyperframes_server::fonts::load_project_fonts;
use hyperframes_server::render::{
    NO_ELEMENTS, RenderOutput, RenderRequest, contact_sheet, extension, extension_fits, format_name, is_still, is_video, render_frames, render_html, render_options,
    render_project, spread_times,
};
use hyperframes_server::store::{bridge_can_patch, resolve_html_path};
use rattlefx_engine::aep::import::{AepImportReport, import_aep as read_aep, import_aepx};
use rattlefx_engine::export::encode_png;
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::lottie::{import_dotlottie, import_lottie_json};
use rattlefx_engine::model::{LayerKind, Project};
use serde_json::json;

use crate::cli::*;
use crate::output::{CmdResult, Report, usage_error};

const DEFAULT_SNAPSHOT_COUNT: usize = 5;
const CONTACT_SHEET_MAX_SIDE: u32 = 2400;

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
        Self::open_with_comp(path, None)
    }

    fn open_with_comp(path: &Path, comp: Option<&str>) -> Result<Self, HfError> {
        let path = resolve_html_path(path)?;
        let ext = ext_of(&path);
        if !matches!(ext.as_str(), "html" | "htm" | "ecproj") {
            return Err(HfError::new("unsupported-input", format!("Cannot read {} as a composition", path.display()))
                .with_hint("Pass a project directory, an .html or an .ecproj file"));
        }
        let absolute = fs::canonicalize(&path).map_err(|e| io_error(&path, &e))?;
        let dir = absolute.parent().unwrap_or(Path::new("/")).to_path_buf();
        let text = read_text(&path)?;
        load_project_fonts(&path);
        let source = if ext == "ecproj" {
            let project = Project::load_ecproj_str_with_base_for_comp(&text, Some(&dir), comp)
                .map_err(|e| HfError::new("invalid-ecproj", e))?;
            Source::Ecproj(Box::new(project))
        } else {
            Source::Html(text)
        };
        Ok(Self { path, dir, source })
    }

    fn project(&self) -> Result<Project, HfError> {
        match &self.source {
            Source::Html(html) => Ok(compile_html_to_project(html, Some(&self.dir))?.1),
            Source::Ecproj(project) => Ok(project.as_ref().clone()),
        }
    }

    fn render(&self, req: &RenderRequest) -> Result<RenderOutput, HfError> {
        match &self.source {
            Source::Html(html) => render_html(html, Some(&self.dir), req),
            Source::Ecproj(project) => render_project(project, req),
        }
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

fn resolve_render_input(path: &Path, composition: Option<&Path>) -> PathBuf {
    let Some(comp) = composition else {
        return path.to_path_buf();
    };
    if comp.is_absolute() || comp.exists() {
        return comp.to_path_buf();
    }
    let base = if path.is_dir() {
        path
    } else {
        path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path)
    };
    base.join(comp)
}

pub fn render(a: &RenderArgs) -> CmdResult {
    let (format, output) = render_target(a.format.as_deref(), a.output.as_deref())?;
    let mut req = RenderRequest::new(format);
    req.options = render_options(a.quality.scale, &a.quality.quality, &a.quality.backend)?;
    req.resolution = a.resolution.map(|r| (r.width, r.height));
    (req.time, req.start, req.end, req.fps) = (a.time, a.start, a.end, a.fps);
    let preset = rattlefx_engine::export::EncodePreset::from_str_name(&a.preset)
        .ok_or_else(|| usage_error(format!("Unknown --preset '{}'; use speed, balanced or quality", a.preset)))?;
    req.encode = rattlefx_engine::export::VideoEncodeConfig {
        crf: a.crf.or(Some(23.0)),
        bitrate_kbps: a.bitrate,
        preset,
        intra_only: a.intra_only,
        keyint: None,
        bframes: 0,
    };
    if format == ExportFormat::Lottie && [a.time, a.start, a.end, a.fps].iter().any(Option::is_some) {
        return Err(usage_error("Lottie holds the whole composition; --time, --start, --end and --fps do not apply"));
    }
    if is_still(format) && a.fps.is_some() {
        return Err(usage_error("--fps applies to video formats only"));
    }

    let started = Instant::now();
    let input_path = resolve_render_input(&a.path, a.composition.as_deref());
    if is_frame_stream(&input_path) {
        return render_frame_stream_cmd(&input_path, a, format, output, &req, started);
    }
    let input = Input::open_with_comp(&input_path, a.comp.as_deref())?;
    if a.strict
        && let Source::Html(html) = &input.source
    {
        let report = hyperframes_server::lint::lint(html, Some(&input.dir));
        if report.error_count > 0 {
            return Err(HfError::new(
                "lint-failed",
                format!("{} has {} lint error(s); render aborted by --strict", input.path.display(), report.error_count),
            )
            .with_hint("Run `hyperframes check` to inspect and fix the errors"));
        }
    }
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    let output = output.unwrap_or_else(|| input.project_dir().join(format!("{}.{}", input.name(), extension(format))));
    check_target(&input, &output)?;
    req.lottie_json = ext_of(&output) == "json";

    let mut out = input.render(&req)?;
    if matches!(input.source, Source::Ecproj(_)) {
        out.timings.parse_ms = load_ms;
        out.timings.total_ms += load_ms;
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
        text,
    ))
}

pub fn snapshot(a: &SnapshotArgs) -> CmdResult {
    let options = render_options(a.quality.scale, &a.quality.quality, &a.quality.backend)?;
    if let Some(sheet) = &a.contact_sheet
        && ext_of(sheet) != "png"
    {
        return Err(usage_error(format!("The contact sheet is a PNG file, not {}", sheet.display())));
    }
    if is_frame_stream(&a.path) {
        return snapshot_frame_stream_cmd(&a.path, a, &options);
    }
    let input = Input::open_with_comp(&a.path, a.comp.as_deref())?;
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
    let images = render_frames(&project, &times, &options, None)?;
    let render_ms = started.elapsed().as_secs_f64() * 1000.0;
    let skip_sheet = a.no_end && a.contact_sheet.is_none() && times.len() == 1;
    let (sheet_w, sheet_h) = if skip_sheet {
        (0, 0)
    } else {
        let (sheet, sw, sh) = contact_sheet(&images, &times, CONTACT_SHEET_MAX_SIDE)?;
        write_file(&sheet_path, &sheet)?;
        (sw, sh)
    };
    let pngs = images.iter().map(encode_png).collect::<Result<Vec<_>, _>>().map_err(encode_error)?;

    let mut frames = Vec::with_capacity(pngs.len());
    for (((path, png), image), time) in paths.iter().zip(&pngs).zip(&images).zip(&times) {
        write_file(path, png)?;
        let path = path.display().to_string();
        frames.push(json!({ "time": time, "path": path, "width": image.width, "height": image.height }));
    }
    let unread = matches!(input.source, Source::Html(_)) && !bridge_can_patch();
    let warnings: Vec<&str> = unread.then_some(NO_ELEMENTS).into_iter().collect();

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
            "warnings": warnings,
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
    check_target(&input, &a.output)?;
    let mut req = RenderRequest::new(ExportFormat::Lottie);
    req.lottie_json = ext == "json";
    let out = input.render(&req)?;
    write_file(&a.output, &out.bytes)?;
    let text = format!("Exported {} ({})", a.output.display(), size_text(out.bytes.len()));
    Ok(Report::new(json!({ "output": a.output.display().to_string(), "bytes": out.bytes.len(), "warnings": out.warnings }), text))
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
    match &input.source {
        Source::Ecproj(project) => write_project(a, project, Vec::new()),
        Source::Html(_) if !bridge_can_patch() => {
            Err(HfError::new("bridge-unavailable", "This build's HTML bridge does not read HTML elements")
                .with_hint("Use a build with the full hyperframes-bridge"))
        }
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
                    .with_hint("Use h264 (or mp4), hevc, av1, prores (or mov), webm, gif, exr, png, jpeg or lottie")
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
    check_replaceable(&a.output)
}

/// Refuses, before any slow work, to replace the input or media that the composition uses.
fn check_target(input: &Input, output: &Path) -> Result<(), HfError> {
    check_replaceable(output)?;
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

/// `write_output` refuses these too, but only after the render.
fn check_replaceable(output: &Path) -> Result<(), HfError> {
    if fs::metadata(output).is_ok_and(|m| !m.is_file()) {
        return Err(HfError::new("invalid-output", format!("{} is not a regular file", output.display()))
            .with_hint("Name a file to create or replace"));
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
        summary,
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

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), HfError> {
    write_output(&IoPolicy::unrestricted(), path, bytes).map(|_| ())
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

fn is_frame_stream(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".hf-frames.json"))
}

fn load_frame_stream(path: &Path) -> Result<hyperframes_bridge::frame_stream::FrameStreamSpec, HfError> {
    let text = read_text(path)?;
    serde_json::from_str(&text)
        .map_err(|e| HfError::new("invalid-frame-stream", format!("Cannot parse {}: {e}", path.display())))
}

fn render_frame_stream_cmd(
    input_path: &Path,
    a: &RenderArgs,
    format: ExportFormat,
    output: Option<PathBuf>,
    req: &RenderRequest,
    started: Instant,
) -> CmdResult {
    use hyperframes_bridge::frame_stream::{render_frame_stream_frame, render_frame_stream_mp4};

    let mut spec = load_frame_stream(input_path)?;
    if let Some(fps) = a.fps {
        spec.fps = fps;
    }
    if let Some((rw, rh)) = req.resolution {
        spec.width = rw;
        spec.height = rh;
    }
    let parent = input_path.parent();
    let stem = input_path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".hf-frames.json"))
        .unwrap_or("render");
    let out_path = output.unwrap_or_else(|| {
        parent.unwrap_or(Path::new(".")).join(format!("{stem}.{}", extension(format)))
    });
    check_replaceable(&out_path)?;

    if let Some(t) = a.time
        && (!t.is_finite() || t < 0.0)
    {
        return Err(HfError::new("invalid-time", format!("--time must be a finite non-negative number, got {t}")));
    }
    if matches!(format, ExportFormat::Png | ExportFormat::Jpeg) {
        let t = a.time.unwrap_or(0.0).max(0.0);
        let idx = (t * spec.fps.max(1.0)).round() as usize;
        let img = render_frame_stream_frame(&spec, idx, parent, &req.options).map_err(HfError::from)?;
        let bytes = if format == ExportFormat::Png {
            encode_png(&img).map_err(encode_error)?
        } else {
            rattlefx_engine::export::encode_jpeg(&img, 92).map_err(encode_error)?
        };
        write_file(&out_path, &bytes)?;
        let total_ms = started.elapsed().as_secs_f64() * 1000.0;
        let summary = format!(
            "Rendered {} (frame {idx}, {}x{}, {}, {:.1} ms)",
            out_path.display(),
            img.width,
            img.height,
            size_text(bytes.len()),
            total_ms
        );
        return Ok(Report::new(
            json!({
                "output": out_path.display().to_string(),
                "format": format_name(format),
                "width": img.width,
                "height": img.height,
                "frame": idx,
                "bytes": bytes.len(),
                "totalMs": total_ms,
            }),
            summary,
        ));
    }

    if format != ExportFormat::Mp4H264 {
        return Err(HfError::new(
            "unsupported-format",
            format!("Frame streams support only mp4 (h264), png, and jpeg; cannot render as {}", format_name(format)),
        ));
    }
    let (bytes, rep) = render_frame_stream_mp4(&spec, parent, &req.options, &req.encode, a.start, a.end)
        .map_err(HfError::from)?;
    write_file(&out_path, &bytes)?;
    let summary = format!(
        "Rendered {}\n  {}x{}, {} frames at {} fps, {}\n  cache {:.1} ms ({}v/{}i), audio {:.1} ms, render+h264 {:.1} ms, mux {:.1} ms, total {:.1} ms ({:.1} fps)",
        out_path.display(),
        rep.width,
        rep.height,
        rep.frames,
        rep.fps,
        size_text(bytes.len()),
        rep.precache_ms,
        rep.cached_videos,
        rep.cached_images,
        rep.audio_ms,
        rep.render_ms,
        rep.encode_ms,
        rep.total_ms,
        rep.fps_achieved
    );
    Ok(Report::new(
        json!({
            "output": out_path.display().to_string(),
            "format": format_name(format),
            "width": rep.width,
            "height": rep.height,
            "frames": rep.frames,
            "fps": rep.fps,
            "bytes": bytes.len(),
            "timings": rep,
        }),
        summary,
    ))
}

fn snapshot_frame_stream_cmd(
    input_path: &Path,
    a: &SnapshotArgs,
    options: &rattlefx_engine::compositor::RenderOptions,
) -> CmdResult {
    use hyperframes_bridge::frame_stream::render_frame_stream_frame;

    let spec = load_frame_stream(input_path)?;
    let parent = input_path.parent();
    let fps = if spec.fps.is_finite() && spec.fps > 0.0 { spec.fps } else { 24.0 };
    let dur = (spec.frames.len() as f64 / fps).max(1.0 / fps);
    let mut times = if a.at.is_empty() {
        spread_times(a.count.map_or(DEFAULT_SNAPSHOT_COUNT, |n| n as usize), dur)
    } else {
        a.at.clone()
    };
    times.sort_by(f64::total_cmp);
    times.dedup();

    if times.len() == 1
        && let Some(out_file) = a.out_dir.as_ref().filter(|p| ext_of(p) == "png")
    {
        check_replaceable(out_file)?;
        let started = Instant::now();
        let t = times[0].max(0.0);
        let idx = (t * fps).round() as usize;
        let img = render_frame_stream_frame(&spec, idx, parent, options).map_err(HfError::from)?;
        let png = encode_png(&img).map_err(encode_error)?;
        write_file(out_file, &png)?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let summary = format!(
            "Wrote {} (frame {idx} @ {t:.3}s, {}x{}, {:.1} ms)",
            out_file.display(),
            img.width,
            img.height,
            ms
        );
        return Ok(Report::new(
            json!({
                "path": out_file.display().to_string(),
                "time": t,
                "frame": idx,
                "width": img.width,
                "height": img.height,
                "renderMs": ms,
            }),
            summary,
        ));
    }

    let out_dir = a
        .out_dir
        .clone()
        .unwrap_or_else(|| parent.unwrap_or(Path::new(".")).join("snapshots"));
    let sheet_path = a.contact_sheet.clone().unwrap_or_else(|| out_dir.join("contact-sheet.png"));
    let digits = times.len().to_string().len().max(3);
    let paths: Vec<PathBuf> = times
        .iter()
        .enumerate()
        .map(|(i, t)| out_dir.join(format!("frame-{i:0digits$}-{t:.3}s.png")))
        .collect();
    for path in paths.iter().chain([&sheet_path]) {
        check_replaceable(path)?;
    }

    let started = Instant::now();
    let mut images = Vec::with_capacity(times.len());
    for &t in &times {
        let idx = (t.max(0.0) * fps).round() as usize;
        images.push(render_frame_stream_frame(&spec, idx, parent, options).map_err(HfError::from)?);
    }
    let render_ms = started.elapsed().as_secs_f64() * 1000.0;
    let skip_sheet = a.no_end && a.contact_sheet.is_none() && times.len() == 1;
    let (sheet_w, sheet_h) = if skip_sheet {
        (0, 0)
    } else {
        let (sheet, sw, sh) = contact_sheet(&images, &times, CONTACT_SHEET_MAX_SIDE)?;
        write_file(&sheet_path, &sheet)?;
        (sw, sh)
    };
    let mut frames = Vec::with_capacity(images.len());
    for ((path, image), time) in paths.iter().zip(&images).zip(&times) {
        let png = encode_png(image).map_err(encode_error)?;
        write_file(path, &png)?;
        frames.push(json!({ "time": time, "path": path.display().to_string(), "width": image.width, "height": image.height }));
    }
    let summary = format!(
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
        summary,
    ))
}
