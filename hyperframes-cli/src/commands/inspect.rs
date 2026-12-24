use std::path::{Path, PathBuf};

use hyperframes_bridge::{CompositionDocument, DiagnosticSeverity, parse_html};
use hyperframes_server::{HfError, guard, inspect, lint};
use serde_json::{Value, json};

use crate::cli::{CheckArgs, PathArg};
use crate::commands::system;
use crate::output::{CmdResult, Report};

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
