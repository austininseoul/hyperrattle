//! Bridge diagnostics with line, column and fix hint, plus safe-area and contrast checks.

use std::path::Path;

use hyperframes_bridge::{
    CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfElement, HfElementKind, lint_html, parse_html,
};
use serde::Serialize;

/// Text must stay inside this share of the frame, centred.
const TITLE_SAFE: f64 = 0.8;
const ACTION_SAFE: f64 = 0.9;
/// WCAG AA for large text, which is what video type is.
const MIN_CONTRAST: f64 = 3.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub message: String,
    pub element_id: Option<String>,
    pub attribute: Option<String>,
    /// 1-based; `null` when the bridge gave no position and none could be derived.
    pub line: Option<usize>,
    /// 1-based, in characters.
    pub column: Option<usize>,
    pub span: Option<(usize, usize)>,
    pub fix_hint: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LintReport {
    pub ok: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub findings: Vec<Finding>,
}

pub fn lint(html: &str, base_dir: Option<&Path>) -> LintReport {
    let mut diagnostics = lint_html(html, base_dir);
    if let Ok(doc) = parse_html(html, base_dir) {
        layout_checks(&doc, &mut diagnostics);
    }
    let findings: Vec<Finding> = diagnostics.into_iter().map(|d| locate(html, d)).collect();
    let count = |s: DiagnosticSeverity| findings.iter().filter(|f| f.severity == s).count();
    let error_count = count(DiagnosticSeverity::Error);
    LintReport {
        ok: error_count == 0,
        error_count,
        warning_count: count(DiagnosticSeverity::Warning),
        info_count: count(DiagnosticSeverity::Info),
        findings,
    }
}

/// 1-based line and column of a byte offset.
pub fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut end = offset.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[line_start..].chars().count() + 1)
}

fn locate(html: &str, d: HfDiagnostic) -> Finding {
    let offset = d.span.map(|s| s.0).or_else(|| {
        let tag = find_tag(html, d.element_id.as_deref()?)?;
        let attribute = d.attribute.as_deref().and_then(|a| {
            let open = &html[tag..];
            let open = &open[..open.find('>').unwrap_or(open.len())];
            open.find(a).map(|i| tag + i)
        });
        Some(attribute.unwrap_or(tag))
    });
    let position = offset.map(|o| line_col(html, o));
    Finding {
        fix_hint: fix_hint(&d),
        severity: d.severity,
        code: d.code,
        message: d.message,
        element_id: d.element_id,
        attribute: d.attribute,
        line: position.map(|p| p.0),
        column: position.map(|p| p.1),
        span: d.span,
    }
}

/// Byte offset of the `<` of the element with this id.
fn find_tag(html: &str, id: &str) -> Option<usize> {
    [format!(" id=\"{id}\""), format!(" id='{id}'"), format!(" data-hf-id=\"{id}\"")]
        .iter()
        .filter_map(|needle| html.find(needle.as_str()))
        .min()
        .and_then(|at| html[..at].rfind('<'))
}

fn fix_hint(d: &HfDiagnostic) -> String {
    let code = d.code.to_ascii_lowercase();
    let subject = d.element_id.as_deref().map_or_else(|| "the element".to_string(), |id| format!("#{id}"));
    if code.contains("empty") {
        return "Start from a template: `hyperframes init <dir>`".to_string();
    }
    if code == "text-outside-title-safe" || code == "element-off-canvas" {
        return format!("Move or resize {subject} so that it stays inside the safe area");
    }
    if code == "low-contrast" {
        return format!("Change the color or background of {subject} to reach a contrast of {MIN_CONTRAST}:1");
    }
    if code.contains("effect") || code.contains("fx") {
        return "Find valid effect ids and parameters with `hyperframes effects --search <name> --json`".to_string();
    }
    if code.contains("duration") {
        return format!("Set data-duration on {subject} to a number of seconds above 0");
    }
    if code.contains("composition") || code.contains("root") || code.contains("stage") {
        return "Add one root element with data-composition-id, data-width, data-height and data-duration".to_string();
    }
    if code.contains("asset") || code.contains("src") || code.contains("missing-file") {
        return format!("Put the file in assets/ and point src of {subject} at it with a relative path");
    }
    match &d.attribute {
        Some(attribute) => format!("Correct {attribute} on {subject}"),
        None => format!("Correct {subject} as the message describes"),
    }
}

fn layout_checks(doc: &CompositionDocument, out: &mut Vec<HfDiagnostic>) {
    let (w, h) = (f64::from(doc.width), f64::from(doc.height));
    for e in &doc.elements {
        // A moving or 3D element's authored rect does not say where it is seen.
        let static_position = !e.is_3d
            && e.keyframes.is_empty()
            && e.expressions.is_empty()
            && e.rect.width > 0.0
            && e.rect.height > 0.0;
        if static_position && e.kind == HfElementKind::Text {
            if !inside(e, w, h, ACTION_SAFE) {
                out.push(warning(e, "text-outside-action-safe", "Text extends outside the 90% action-safe area"));
            } else if !inside(e, w, h, TITLE_SAFE) {
                out.push(info(e, "text-outside-title-safe", "Text extends outside the 80% title-safe area"));
            }
        }
        if static_position
            && (e.rect.x >= w
                || e.rect.y >= h
                || e.rect.x + e.rect.width <= 0.0
                || e.rect.y + e.rect.height <= 0.0)
        {
            out.push(warning(e, "element-off-canvas", "Element is completely outside the frame"));
        }
        if e.kind == HfElementKind::Text
            && let Some(fg) = e.style.color.as_deref().and_then(parse_hex)
            && let Some(bg) = parse_hex(e.style.background.as_deref().unwrap_or(&doc.background))
        {
            let ratio = contrast(fg, bg);
            if ratio < MIN_CONTRAST {
                out.push(warning(
                    e,
                    "low-contrast",
                    &format!("Text contrast is {ratio:.1}:1; at least {MIN_CONTRAST}:1 is legible"),
                ));
            }
        }
    }
}

fn inside(e: &HfElement, w: f64, h: f64, share: f64) -> bool {
    let (mx, my) = (w * (1.0 - share) / 2.0, h * (1.0 - share) / 2.0);
    // Half a pixel absorbs rounding in authored percentages.
    e.rect.x >= mx - 0.5
        && e.rect.y >= my - 0.5
        && e.rect.x + e.rect.width <= w - mx + 0.5
        && e.rect.y + e.rect.height <= h - my + 0.5
}

fn warning(e: &HfElement, code: &str, message: &str) -> HfDiagnostic {
    diagnostic(e, DiagnosticSeverity::Warning, code, message)
}

fn info(e: &HfElement, code: &str, message: &str) -> HfDiagnostic {
    diagnostic(e, DiagnosticSeverity::Info, code, message)
}

fn diagnostic(e: &HfElement, severity: DiagnosticSeverity, code: &str, message: &str) -> HfDiagnostic {
    HfDiagnostic {
        severity,
        code: code.to_string(),
        message: message.to_string(),
        element_id: Some(e.id.clone()),
        attribute: None,
        span: (e.html_span != (0, 0)).then_some(e.html_span),
    }
}

/// Opaque `#rgb` and `#rrggbb` only: other forms may be translucent or need the cascade.
fn parse_hex(css: &str) -> Option<[f64; 3]> {
    let hex = css.trim().strip_prefix('#')?;
    let digits: Vec<f64> = hex.chars().map(|c| c.to_digit(16).map(f64::from)).collect::<Option<_>>()?;
    match digits.as_slice() {
        [r, g, b] => Some([r / 15.0, g / 15.0, b / 15.0]),
        [r1, r0, g1, g0, b1, b0] => {
            Some([(r1 * 16.0 + r0) / 255.0, (g1 * 16.0 + g0) / 255.0, (b1 * 16.0 + b0) / 255.0])
        }
        _ => None,
    }
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let luminance = |c: [f64; 3]| {
        let [r, g, b] = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}
