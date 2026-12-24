//! Bridge diagnostics with line, column and fix hint, plus safe-area and contrast checks.

use std::path::Path;

use hyperframes_bridge::{
    CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfElement, HfElementKind, lint_html, parse_html,
};
use serde::Serialize;

use crate::store::{UNREAD_HTML, bridge_can_patch};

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
    if !bridge_can_patch() {
        diagnostics.push(HfDiagnostic {
            severity: DiagnosticSeverity::Warning,
            code: "bridge-unavailable".to_string(),
            message: UNREAD_HTML.to_string(),
            element_id: None,
            attribute: None,
            span: None,
        });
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
    if code == "bridge-unavailable" {
        return "Check the project again with a build that has the full hyperframes-bridge".to_string();
    }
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
        let static_position = has_known_rect(e);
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
            && let Some(backdrops) = backdrops(doc, e)
        {
            let ratio = backdrops.into_iter().map(|bg| contrast(fg, bg)).fold(0.0, f64::max);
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

fn has_known_rect(e: &HfElement) -> bool {
    !e.is_3d && e.keyframes.is_empty() && e.expressions.is_empty() && e.rect.width > 0.0 && e.rect.height > 0.0
}

/// Every color that may lie behind the text, `None` if one of them is not known.
///
/// The document does not say which element is in front, so text counts as illegible only when it
/// is illegible on all of them.
fn backdrops(doc: &CompositionDocument, text: &HfElement) -> Option<Vec<[f64; 3]>> {
    match own_fill(text) {
        Fill::Color(color) => return Some(vec![color]),
        Fill::Unknown => return None,
        Fill::Nothing => {}
    }
    let mut colors = vec![parse_hex(&doc.background)?];
    for other in doc.elements.iter().filter(|o| o.id != text.id && may_overlap(o, text)) {
        match own_fill(other) {
            Fill::Color(color) => colors.push(color),
            Fill::Unknown => return None,
            Fill::Nothing => {}
        }
    }
    Some(colors)
}

enum Fill {
    Nothing,
    Color([f64; 3]),
    Unknown,
}

fn own_fill(e: &HfElement) -> Fill {
    match e.kind {
        HfElementKind::Audio | HfElementKind::Camera | HfElementKind::Light | HfElementKind::Null => return Fill::Nothing,
        HfElementKind::Text | HfElementKind::Shape => {}
        _ => return Fill::Unknown,
    }
    let image = e.style.css_raw.get("background-image").is_some_and(|v| v.trim() != "none");
    let background = e.style.background.as_deref().or(e.style.css_raw.get("background-color").map(String::as_str));
    match background.map(str::trim) {
        _ if image => Fill::Unknown,
        None | Some("" | "none" | "transparent") => Fill::Nothing,
        Some(css) => match parse_hex(css) {
            // Text stays opaque on its own color, but another element can let its backdrop through.
            Some(color) if e.kind == HfElementKind::Text || is_plain(e) => Fill::Color(color),
            _ => Fill::Unknown,
        },
    }
}

fn is_plain(e: &HfElement) -> bool {
    e.vfx_effects.is_empty()
        && e.mask_path.is_none()
        && e.track_matte.is_none()
        && e.style.opacity.is_none_or(|o| o >= 1.0)
        && e.style.blend_mode.as_deref().is_none_or(|m| m == "normal")
}

fn may_overlap(a: &HfElement, b: &HfElement) -> bool {
    let share_time = a.start < b.start + b.duration && b.start < a.start + a.duration;
    let (p, q) = (&a.rect, &b.rect);
    let share_area = p.x < q.x + q.width && q.x < p.x + p.width && p.y < q.y + q.height && q.y < p.y + p.height;
    share_time && (share_area || !has_known_rect(a) || !has_known_rect(b))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn element(id: &str, kind: &str, x: f64, color: &str, background: Option<&str>) -> serde_json::Value {
        json!({
            "id": id, "hf_id": id, "tag": "div", "kind": kind, "name": id, "start": 0.0, "duration": 1.0, "track_index": 0,
            "rect": { "x": x, "y": 400.0, "width": 200.0, "height": 100.0 },
            "style": { "color": color, "background": background },
        })
    }

    /// Built by hand because the stub bridge finds no elements in any HTML.
    #[test]
    fn contrast_is_judged_only_on_a_known_backdrop() -> Result<(), Box<dyn std::error::Error>> {
        let title = || element("title", "text", 600.0, "#ffffff", None);
        for (name, others, low) in [
            ("page only", vec![], true),
            ("dark panel", vec![element("panel", "shape", 550.0, "", Some("#101010"))], false),
            ("panel like the page", vec![element("panel", "shape", 550.0, "", Some("#f8f8f8"))], true),
            ("panel elsewhere", vec![element("panel", "shape", 1200.0, "", Some("#101010"))], true),
            ("translucent panel", vec![element("panel", "shape", 550.0, "", Some("rgba(0,0,0,0.6)"))], false),
            ("photo", vec![element("photo", "image", 550.0, "", None)], false),
            ("empty box", vec![element("box", "shape", 550.0, "", None)], true),
        ] {
            let mut doc = parse_html("<div data-composition-id=\"main\"></div>", None)?;
            doc.background = "#ffffff".to_string();
            doc.elements = others.into_iter().chain([title()]).map(serde_json::from_value).collect::<Result<_, _>>()?;
            let mut found = Vec::new();
            layout_checks(&doc, &mut found);
            assert_eq!(found.iter().any(|d| d.code == "low-contrast"), low, "{name}: {found:?}");
        }
        Ok(())
    }
}
