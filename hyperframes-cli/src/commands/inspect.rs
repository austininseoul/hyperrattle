use std::path::{Path, PathBuf};

use hyperframes_bridge::{CompositionDocument, DiagnosticSeverity, parse_html};
use hyperframes_server::{HfError, guard, inspect, lint};
use rattlefx_engine::model::Project;
use serde_json::{Value, json};

use crate::cli::{CheckArgs, PathArg};
use crate::commands::system;
use crate::output::{CmdResult, Report};

fn is_ecproj(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ecproj"))
}

fn load_ecproj(path: &Path, comp: Option<&str>) -> Result<(PathBuf, Project), HfError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| HfError::new("io-error", format!("Cannot read {}: {e}", path.display())))?;
    let project = Project::load_ecproj_str_with_base_for_comp(&text, None, comp)
        .map_err(|e| HfError::new("invalid-ecproj", e))?;
    Ok((path.to_path_buf(), project))
}

/// The HTML file, its text and the directory its assets are relative to.
fn read(path: &Path) -> Result<(PathBuf, String, PathBuf), HfError> {
    let file = guard::html_path(path)?;
    let html = std::fs::read_to_string(&file)
        .map_err(|e| HfError::new("io-error", format!("Cannot read {}: {e}", file.display())))?;
    let base = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    Ok((file, html, base))
}

fn parse(path: &Path) -> Result<(PathBuf, CompositionDocument), HfError> {
    let (file, html, base) = read(path)?;
    let doc = parse_html(&html, Some(&base))?;
    Ok((file, doc))
}

pub fn check(a: &CheckArgs) -> CmdResult {
    let (file, html, base) = read(&a.path)?;
    let mut report = lint::lint(&html, Some(&base));
    if a.no_contrast {
        report.findings.retain(|f| f.code != "low-contrast");
        let count = |s: DiagnosticSeverity| report.findings.iter().filter(|f| f.severity == s).count();
        report.error_count = count(DiagnosticSeverity::Error);
        report.warning_count = count(DiagnosticSeverity::Warning);
        report.info_count = count(DiagnosticSeverity::Info);
    }
    let failed = report.error_count > 0 || (a.strict && report.warning_count > 0);
    report.ok = !failed;
    let file = file.display().to_string();
    let mut text = String::new();
    for f in &report.findings {
        let severity = match f.severity {
            DiagnosticSeverity::Error => "error",
            DiagnosticSeverity::Warning => "warning",
            DiagnosticSeverity::Info => "info",
        };
        let position = match (f.line, f.column) {
            (Some(l), Some(c)) => format!("{l}:{c}"),
            _ => "-".to_string(),
        };
        text.push_str(&format!("{position:<8} {severity:<8} {:<28} {}\n         fix: {}\n", f.code, f.message, f.fix_hint));
    }
    text.push_str(&format!(
        "{file}: {} error(s), {} warning(s), {} info",
        report.error_count, report.warning_count, report.info_count
    ));
    let mut body = json!(report);
    body["path"] = Value::String(file);
    Ok(Report::new(body, text).failed_if(failed))
}

pub fn info(a: &PathArg) -> CmdResult {
    if is_ecproj(&a.path) {
        let (file, project) = load_ecproj(&a.path, a.comp.as_deref())?;
        let comp = project
            .active_comp()
            .ok_or_else(|| HfError::new("no-comp", "The project has no active composition"))?;
        let (verification, summary) = system::verification_status();
        let comps: Vec<Value> = project
            .comps()
            .map(|c| json!({ "id": c.id, "name": c.name, "width": c.width, "height": c.height, "fps": c.frame_rate.as_f64(), "duration": c.duration, "layers": c.layers.len() }))
            .collect();
        let body = json!({
            "name": comp.name,
            "id": comp.id,
            "path": file.display().to_string(),
            "resolution": format!("{}x{}", comp.width, comp.height),
            "width": comp.width,
            "height": comp.height,
            "fps": comp.frame_rate.as_f64(),
            "duration": comp.duration,
            "layers": comp.layers.len(),
            "comps": comps,
            "verification": verification,
        });
        let text = format!(
            "name         {}
id           {}
path         {}
resolution   {}x{}
fps          {}
duration     {:.3}s
layers       {}
comps        {}
verification {summary}",
            comp.name,
            comp.id,
            file.display(),
            comp.width,
            comp.height,
            comp.frame_rate.as_f64(),
            comp.duration,
            comp.layers.len(),
            comps.len(),
        );
        return Ok(Report::new(body, text));
    }
    let (file, doc) = parse(&a.path)?;
    let mut body = inspect::info_json(&doc, Some(&file));
    let (verification, summary) = system::verification_status();
    body["verification"] = verification;
    let mut text = String::new();
    for (label, key) in [
        ("name", "name"), ("path", "path"), ("resolution", "resolution"), ("width", "width"),
        ("height", "height"), ("fps", "fps"), ("duration", "duration"), ("background", "background"),
        ("elements", "elements"), ("tracks", "tracks"), ("types", "types"), ("variables", "variables"),
        ("effects", "effects"), ("keyframes", "keyframes"), ("expressions", "expressions"),
    ] {
        let value = body[key].as_str().map_or_else(|| body[key].to_string(), str::to_string);
        text.push_str(&format!("{label:<13}{value}\n"));
    }
    text.push_str(&format!("{:<13}{summary}", "verification"));
    Ok(Report::new(body, text))
}

pub fn timeline(a: &PathArg) -> CmdResult {
    if is_ecproj(&a.path) {
        let (_, project) = load_ecproj(&a.path, a.comp.as_deref())?;
        let comp = project
            .active_comp()
            .ok_or_else(|| HfError::new("no-comp", "The project has no active composition"))?;
        let layers: Vec<Value> = comp
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                json!({
                    "index": i,
                    "id": l.uid,
                    "name": l.name,
                    "kind": l.kind.name(),
                    "start": l.start_time,
                    "inPoint": l.in_point,
                    "outPoint": l.out_point,
                    "enabled": l.enabled,
                    "audioEnabled": l.audio_enabled,
                    "effects": l.effects.len(),
                })
            })
            .collect();
        let mut text = format!(
            "{} (id={})  {}x{}  {} fps  {:.3} s",
            comp.name,
            comp.id,
            comp.width,
            comp.height,
            comp.frame_rate.as_f64(),
            comp.duration
        );
        for (i, l) in comp.layers.iter().enumerate() {
            text.push_str(&format!(
                "
  [{i:>2}] {:>6.2} - {:<6.2} {:<32} {:<8} {} effect(s)",
                l.in_point,
                l.out_point,
                l.name,
                l.kind.name(),
                l.effects.len(),
            ));
        }
        let body = json!({
            "comp": comp.name,
            "id": comp.id,
            "width": comp.width,
            "height": comp.height,
            "fps": comp.frame_rate.as_f64(),
            "duration": comp.duration,
            "layers": layers,
        });
        return Ok(Report::new(body, text));
    }
    let (_, doc) = parse(&a.path)?;
    let body = inspect::timeline_json(&doc);
    let mut text = format!(
        "{}  {}x{}  {} fps  {} s",
        doc.composition_id, doc.width, doc.height, doc.fps, doc.duration
    );
    for track in body["tracks"].as_array().into_iter().flatten() {
        text.push_str(&format!("\ntrack {}", track["index"]));
        for clip in track["clips"].as_array().into_iter().flatten() {
            let count = |key: &str| clip[key].as_array().map_or(0, Vec::len);
            text.push_str(&format!(
                "\n  {:>7.2} - {:<7.2} {:<20} {:<8} {} keyframe(s), {} effect(s)",
                clip["start"].as_f64().unwrap_or_default(),
                clip["end"].as_f64().unwrap_or_default(),
                clip["id"].as_str().unwrap_or_default(),
                clip["kind"].as_str().unwrap_or_default(),
                count("keyframes"),
                count("effects"),
            ));
        }
    }
    Ok(Report::new(body, text))
}
