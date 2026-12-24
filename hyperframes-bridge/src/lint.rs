//! HyperFrames + HyperRattle linter.
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::api::{CompositionDocument, DiagnosticSeverity as Sev, HfDiagnostic, HfElement, HfElementKind, HfKeyframeSpec};
use crate::css::color::parse_color;
use crate::dom::{Dom, NodeId, NodeKind};
use crate::parser::{contract, frame_md, variables};
use crate::{media::assets, vfx};

struct Ctx<'a> {
    dom: &'a Dom,
    root: Option<NodeId>,
    doc: Option<&'a CompositionDocument>,
    base_dir: Option<&'a Path>,
    /// Elements in document pre-order, `<template>` contents excluded unless the composition lives in one.
    elements: Vec<NodeId>,
}

type Rule = fn(&Ctx, &mut Vec<HfDiagnostic>);

const RULES: &[Rule] =
    &[check_root, check_timing, check_ids, check_media, check_overlaps, check_scripts, check_assets, check_vfx, check_layout];

pub fn lint(html: &str, base_dir: Option<&Path>) -> Vec<HfDiagnostic> {
    let dom = Dom::parse(html);
    let elements = collect_elements(&dom);
    if elements.iter().all(|&n| matches!(dom.tag(n), "html" | "head" | "body")) {
        return vec![diag(Sev::Error, "empty-html", "document has no composition content")];
    }
    let root = contract::composition_root(&dom)
        .or_else(|| elements.iter().copied().find(|&n| dom.has_attr(n, "data-composition-id")));
    let parsed = crate::api::parse_html(html, base_dir);
    let ctx = Ctx { dom: &dom, root, doc: parsed.as_ref().ok(), base_dir, elements };
    let mut out = Vec::new();
    for rule in RULES {
        rule(&ctx, &mut out);
    }
    if let Err(e) = &parsed
        && e.code != "unimplemented"
        && !out.iter().any(|d| d.severity == Sev::Error)
    {
        out.push(diag(Sev::Error, &e.code.replace('_', "-"), e.message.clone()));
    }
    if let Some(doc) = ctx.doc {
        out.extend(doc.diagnostics.iter().cloned());
    }
    finish(out)
}

/// Sorts by span then severity; one diagnostic per (code, location, subject).
fn finish(mut out: Vec<HfDiagnostic>) -> Vec<HfDiagnostic> {
    // Reported by this module under `playback-rate-out-of-range`.
    out.retain(|d| d.code != "playback-rate-clamped");
    let rank = |s: Sev| match s {
        Sev::Error => 0u8,
        Sev::Warning => 1,
        Sev::Info => 2,
    };
    let place = |d: &HfDiagnostic| d.span.unwrap_or((usize::MAX, usize::MAX));
    out.sort_by(|a, b| {
        (place(a), rank(a.severity), &a.code, &a.message).cmp(&(place(b), rank(b.severity), &b.code, &b.message))
    });
    let mut seen = HashSet::new();
    out.retain(|d| {
        // Without any location the message is the only thing telling two findings apart.
        let message = (d.span.is_none() && d.element_id.is_none()).then(|| d.message.clone());
        seen.insert((d.code.clone(), d.span, d.element_id.clone(), d.attribute.clone(), message))
    });
    out
}

fn diag(severity: Sev, code: &str, message: impl Into<String>) -> HfDiagnostic {
    HfDiagnostic {
        severity,
        code: code.to_string(),
        message: message.into(),
        element_id: None,
        attribute: None,
        span: None,
    }
}

fn collect_elements(dom: &Dom) -> Vec<NodeId> {
    let walk = |templates: bool| {
        let mut out = Vec::new();
        let mut stack = vec![0];
        while let Some(n) = stack.pop() {
            if dom.is_element(n) {
                out.push(n);
                if !templates && dom.tag(n) == "template" {
                    continue;
                }
            }
            stack.extend(dom.children(n).iter().rev().copied());
        }
        out
    };
    let outer = walk(false);
    if outer.iter().any(|&n| dom.has_attr(n, "data-composition-id")) { outer } else { walk(true) }
}

impl Ctx<'_> {
    /// Diagnostic located at `attribute` of `n` (value span, else attribute, else start tag).
    fn at(&self, sev: Sev, code: &str, n: NodeId, attribute: Option<&str>, message: impl Into<String>) -> HfDiagnostic {
        let attr = attribute.and_then(|a| self.dom.attr_node(n, a));
        let mut d = diag(sev, code, message);
        d.element_id = Some(self.dom.element_key(n));
        d.attribute = attribute.map(str::to_string);
        d.span = attr
            .and_then(|a| a.value_span.or(a.span))
            .or_else(|| self.dom.element(n).and_then(|e| e.start_tag));
        d
    }

    /// Text of each inline `<style>` / `<script>` with its source offset.
    fn raw_text<'s>(&'s self, tag: &'s str) -> impl Iterator<Item = (NodeId, usize, &'s str)> {
        self.elements.iter().filter(move |&&n| self.dom.tag(n) == tag).flat_map(move |&n| {
            self.dom.children(n).iter().filter_map(move |&c| {
                let node = self.dom.nodes.get(c)?;
                match &node.kind {
                    NodeKind::Text(t) => Some((n, node.span?.0, t.as_str())),
                    _ => None,
                }
            })
        })
    }
}

fn number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn check_root(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    let Some(root) = cx.root else {
        out.push(diag(Sev::Error, "root-missing-composition-id", "no element carries data-composition-id"));
        return;
    };
    if !cx.dom.has_attr(root, "data-composition-id") {
        let msg = "composition root has no data-composition-id";
        out.push(cx.at(Sev::Error, "root-missing-composition-id", root, None, msg));
    }
    let preset = cx.elements.iter().any(|&n| cx.dom.has_attr(n, "data-resolution"));
    for name in ["data-width", "data-height"] {
        match cx.dom.attr(root, name) {
            Some(v) if !v.contains("{{") && number(v).is_none_or(|v| v < 1.0) => {
                let msg = format!("{name} `{v}` is not a positive number");
                out.push(cx.at(Sev::Error, "root-invalid-dimensions", root, Some(name), msg));
            }
            None if !preset => {
                let msg = format!("composition root is missing {name}");
                out.push(cx.at(Sev::Error, "root-missing-dimensions", root, None, msg));
            }
            _ => {}
        }
    }
    out.extend(variables::collect_variables(cx.dom, root).1);
}

fn check_timing(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    if let Some(root) = cx.root {
        // Natural media lengths are irrelevant to reference validity; any positive value will do.
        out.extend(contract::resolve_timings(cx.dom, root, &|_| Some(1.0)).1);
    }
    for &n in &cx.elements {
        let mut range = |name: &str, sev, code: &str, ok: &dyn Fn(f64) -> bool, expected: &str| {
            if let Some(v) = cx.dom.attr(n, name)
                && !v.contains("{{")
                && !number(v).is_some_and(ok)
            {
                out.push(cx.at(sev, code, n, Some(name), format!("{name} `{v}` must be {expected}")));
            }
        };
        range("data-duration", Sev::Error, "invalid-data-duration", &|d| d > 0.0, "a positive number of seconds");
        let rate = |r| (0.1..=5.0).contains(&r);
        range("data-playback-rate", Sev::Warning, "playback-rate-out-of-range", &rate, "within 0.1..5.0");
        let volume = |v| (0.0..=1.0).contains(&v);
        range("data-volume", Sev::Warning, "media-invalid-volume", &volume, "within 0..1");
    }
}

fn check_ids(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    let mut seen = HashSet::new();
    for &n in &cx.elements {
        let Some(id) = cx.dom.attr(n, "id").filter(|i| !i.is_empty()) else { continue };
        if !seen.insert(id) {
            // Duplicates only break the render when timing or media lookup depends on the id.
            let timed = matches!(cx.dom.tag(n), "audio" | "video") || cx.dom.has_attr(n, "data-start");
            let sev = if timed { Sev::Error } else { Sev::Warning };
            out.push(cx.at(sev, "duplicate-id", n, Some("id"), format!("id `{id}` is used more than once")));
        }
    }
}

fn check_media(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    for &n in &cx.elements {
        let tag = cx.dom.tag(n);
        if !matches!(tag, "audio" | "video") {
            continue;
        }
        let timed = cx.dom.has_attr(n, "data-start");
        if cx.dom.attr(n, "id").is_none_or(str::is_empty) {
            let sev = if timed { Sev::Error } else { Sev::Warning };
            out.push(cx.at(sev, "media-missing-id", n, None, format!("<{tag}> needs an id to be scheduled")));
        }
        if !timed {
            let msg = format!("<{tag}> has no data-start");
            out.push(cx.at(Sev::Warning, "media-missing-data-start", n, None, msg));
        }
        let sourced = ["src", "data-var-src"].iter().any(|a| cx.dom.has_attr(n, a))
            || cx.dom.child_elements(n).iter().any(|&c| cx.dom.tag(c) == "source");
        if !sourced {
            out.push(cx.at(Sev::Warning, "media-missing-src", n, None, format!("<{tag}> has no source")));
        }
        if tag == "video"
            && let Some(src) = cx.dom.attr(n, "src")
        {
            let path = src.split(['?', '#']).next().unwrap_or_default();
            let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            if matches!(ext.as_str(), "mov" | "webm" | "mkv" | "avi") {
                let msg = format!("`.{ext}` video depends on the decoder's codec support; H.264 MP4 is safest");
                out.push(cx.at(Sev::Info, "video-codec", n, Some("src"), msg));
            }
        }
    }
}

fn check_overlaps(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    let Some(root) = cx.root else { return };
    let (clips, _) = contract::resolve_timings(cx.dom, root, &|_| None);
    let mut tracks: HashMap<(Option<NodeId>, i32), Vec<_>> = HashMap::new();
    for c in clips.iter().filter(|c| cx.dom.has_attr(c.node, "data-track-index")) {
        tracks.entry((cx.dom.parent(c.node), c.track_index)).or_default().push(c);
    }
    for list in tracks.values_mut() {
        list.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut end = f64::NEG_INFINITY;
        for c in list.iter() {
            if c.start < end - 1e-6 {
                let msg = format!("clip overlaps an earlier clip on track {}", c.track_index);
                out.push(cx.at(Sev::Warning, "overlapping-clips", c.node, Some("data-track-index"), msg));
            }
            if let Some(d) = c.duration {
                end = end.max(c.start + d);
            }
        }
    }
}

/// Blanks JS / CSS block comments (and JS line comments), preserving byte offsets.
fn strip_comments(code: &str, line_comments: bool) -> String {
    let mut bytes = code.as_bytes().to_vec();
    let (mut i, mut quote) = (0, None);
    while let Some(&b) = bytes.get(i) {
        match (quote, b, bytes.get(i + 1)) {
            (Some(_), b'\\', _) => i += 1,
            (Some(q), _, _) if b == q || (b == b'\n' && q != b'`') => quote = None,
            (Some(_), _, _) => {}
            (None, b'"' | b'\'' | b'`', _) => quote = Some(b),
            (None, b'/', Some(&next)) if next == b'*' || (next == b'/' && line_comments) => {
                let block = next == b'*';
                let rest = bytes.get(i + 2..).unwrap_or_default();
                let found = if block {
                    rest.windows(2).position(|w| w == b"*/").map(|p| p + 2)
                } else {
                    rest.iter().position(|&c| c == b'\n')
                };
                let end = found.map_or(bytes.len(), |p| i + 2 + p);
                if let Some(slice) = bytes.get_mut(i..end) {
                    slice.iter_mut().filter(|c| **c != b'\n').for_each(|c| *c = b' ');
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Keys assigned as `__timelines["k"] =` or `__timelines.k =`, with their offsets.
fn timeline_keys(js: &str) -> Vec<(usize, &str)> {
    js.match_indices("__timelines")
        .filter_map(|(at, m)| {
            let rest = js.get(at + m.len()..)?;
            let (key, after) = if let Some(r) = rest.strip_prefix('[') {
                let r = r.trim_start();
                let q = r.chars().next().filter(|c| matches!(c, '"' | '\''))?;
                r.get(1..)?.split_once(q)?
            } else {
                let r = rest.strip_prefix('.')?;
                let end = r.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))?;
                r.split_at_checked(end)?
            };
            let after = after.trim_start().trim_start_matches(']').trim_start();
            (after.starts_with('=') && !after.starts_with("==")).then_some((at, key))
        })
        .collect()
}

fn check_scripts(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    let ids: HashSet<&str> = (0..cx.dom.nodes.len()).filter_map(|n| cx.dom.attr(n, "data-composition-id")).collect();
    let scripts: Vec<_> = cx.raw_text("script").map(|(n, at, t)| (n, at, strip_comments(t, true))).collect();
    let registers = scripts.iter().any(|s| s.2.contains("__timelines"));
    let paused = scripts.iter().any(|s| s.2.contains("paused"));
    for (n, offset, js) in &scripts {
        let mut hit = |sev, code: &str, at: usize, len: usize, message: String| {
            let mut d = cx.at(sev, code, *n, None, message);
            d.span = Some((offset + at, offset + at + len));
            out.push(d);
        };
        if let Some(at) = js.find("gsap.timeline(") {
            if !registers {
                let msg = "GSAP timeline is never registered on window.__timelines".to_string();
                hit(Sev::Warning, "missing-timeline-registry", at, 13, msg);
            }
            // Options passed through a variable cannot be judged statically.
            let args = js.get(at + 14..).unwrap_or_default().trim_start();
            if !paused && (args.starts_with(')') || args.starts_with('{')) {
                let msg = "timeline should be created with { paused: true }".to_string();
                hit(Sev::Warning, "timeline-not-paused", at, 13, msg);
            }
        }
        for (at, key) in timeline_keys(js) {
            if !ids.is_empty() && !ids.contains(key) {
                let msg = format!("timeline key `{key}` matches no data-composition-id");
                hit(Sev::Warning, "timeline-id-mismatch", at, 11, msg);
            }
        }
        for (at, m) in js.match_indices("repeat") {
            let rest = js.get(at + m.len()..).unwrap_or_default().trim_start();
            if rest.strip_prefix(':').is_some_and(|v| v.trim_start().starts_with("-1")) {
                let msg = "repeat: -1 never ends; use a finite repeat count".to_string();
                hit(Sev::Warning, "infinite-repeat", at, m.len(), msg);
            }
        }
        for needle in ["Math.random", "Date.now"] {
            if let Some(at) = js.find(needle) {
                let msg = format!("{needle} is nondeterministic in browsers (this runtime seeds it)");
                hit(Sev::Info, "non-deterministic-code", at, needle.len(), msg);
            }
        }
    }
}

/// Classifies one referenced URL; `d` carries its location.
fn check_asset(cx: &Ctx, src: &str, is_script: bool, mut d: HfDiagnostic, out: &mut Vec<HfDiagnostic>) {
    let src = src.trim();
    let lower = src.to_ascii_lowercase();
    // Fragments, templated values and non-file schemes are not assets on disk.
    let skipped = ["#", "__", "data:", "blob:", "mailto:", "javascript:", "about:", "var("];
    if src.is_empty() || src.contains("{{") || src.contains("${") || skipped.iter().any(|p| lower.starts_with(p)) {
        return;
    }
    if ["http:", "https:", "//"].iter().any(|p| lower.starts_with(p)) {
        // Script CDNs (GSAP and friends) are replaced natively.
        if !is_script {
            d.message = format!("external asset is not fetched (no network): {src}");
            out.push(d);
        }
    } else if cx.base_dir.is_some()
        && let Err(e) = assets::resolve_src(src, cx.base_dir)
    {
        d.severity = if is_script { Sev::Warning } else { Sev::Error };
        d.code = "asset-missing".to_string();
        d.message = e;
        out.push(d);
    }
}

fn css_urls(css: &str) -> impl Iterator<Item = (usize, &str)> {
    css.match_indices("url(").filter_map(|(at, m)| {
        let rest = css.get(at + m.len()..)?.trim_start();
        let url = match rest.chars().next()? {
            q @ ('"' | '\'') => rest.get(1..)?.split_once(q)?.0,
            _ => rest.split_once(')')?.0.trim_end(),
        };
        Some((at, url))
    })
}

fn check_assets(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    const ATTRS: [&str; 5] = ["src", "href", "poster", "data-lottie-src", "data-aep-src"];
    for &n in &cx.elements {
        let tag = cx.dom.tag(n);
        let rel = cx.dom.attr(n, "rel").unwrap_or_default();
        let hint = tag == "link" && ["preconnect", "dns-prefetch"].iter().any(|r| rel.contains(r));
        for name in ATTRS {
            if let Some(v) = cx.dom.attr(n, name)
                && !(name == "href" && (matches!(tag, "a" | "area" | "base") || hint))
            {
                let d = cx.at(Sev::Warning, "external-asset", n, Some(name), "");
                check_asset(cx, v, tag == "script", d, out);
            }
        }
        if let Some(style) = cx.dom.attr(n, "style") {
            for (_, url) in css_urls(style) {
                let d = cx.at(Sev::Warning, "external-asset", n, Some("style"), "");
                check_asset(cx, url, false, d, out);
            }
        }
    }
    for (n, offset, css) in cx.raw_text("style") {
        let css = strip_comments(css, false);
        for (at, url) in css_urls(&css) {
            let mut d = cx.at(Sev::Warning, "external-asset", n, None, "");
            d.span = Some((offset + at, offset + at + 4 + url.len()));
            check_asset(cx, url, false, d, out);
        }
    }
}

fn check_vfx(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    let mut uid = 1;
    for &n in &cx.elements {
        let Some(element) = cx.dom.element(n) else { continue };
        for attr in &element.attrs {
            let name = attr.name.to_ascii_lowercase();
            let value = attr.value.as_str();
            let mut report = |sev, code: &str, message: String| out.push(cx.at(sev, code, n, Some(&name), message));
            match name.as_str() {
                "data-fx" | "data-effect" => {
                    let parsed = if name == "data-fx" {
                        Ok(vfx::effects::parse_fx_shorthand(value))
                    } else {
                        vfx::effects::parse_effect_json(value)
                    };
                    match parsed {
                        Ok((effects, _)) => {
                            for e in effects.iter().filter(|e| vfx::effects::resolve_effect(&e.effect_id).is_none()) {
                                let close = vfx::effects::closest_effects(&e.effect_id, 3).join(", ");
                                let msg = format!("unknown effect `{}`; closest: {close}", e.effect_id);
                                report(Sev::Warning, "unknown-effect", msg);
                            }
                        }
                        Err(e) => report(Sev::Error, "invalid-effect-json", e),
                    }
                }
                "data-blend-mode" if vfx::masks::parse_blend_mode(value).is_none() => {
                    report(Sev::Warning, "unknown-blend-mode", format!("unknown blend mode `{value}`"));
                }
                "data-mask" => {
                    let mode = cx.dom.attr(n, "data-mask-mode");
                    let feather = cx.dom.attr(n, "data-mask-feather");
                    if let Err(e) = vfx::masks::build_masks(value, mode, feather, &mut uid) {
                        report(Sev::Warning, "invalid-mask", e);
                    }
                }
                "data-track-matte" => match vfx::masks::parse_track_matte(value) {
                    None => report(Sev::Warning, "invalid-track-matte", format!("invalid track matte `{value}`")),
                    Some((_, Some(target)))
                        if cx.dom.element_by_id(&target).is_none() && cx.dom.find_by_key(&target).is_none() =>
                    {
                        let msg = format!("track matte target `{target}` does not exist");
                        report(Sev::Warning, "track-matte-target-missing", msg);
                    }
                    Some(_) => {}
                },
                "data-layer-style" => {
                    let built = vfx::styles::parse_layer_styles(value).and_then(|styles| {
                        styles.iter().try_for_each(|s| vfx::styles::build_layer_style(s, &mut uid).map(drop))
                    });
                    if let Err(e) = built {
                        report(Sev::Warning, "invalid-layer-style", e);
                    }
                }
                "data-keyframes" => {
                    if let Err(e) = serde_json::from_str::<Vec<HfKeyframeSpec>>(value) {
                        report(Sev::Error, "invalid-keyframes", format!("invalid data-keyframes JSON: {e}"));
                    }
                }
                _ if name.starts_with("data-expr-") => {
                    if let Err(e) = rattlefx_engine::expr::parser::parse_program(value) {
                        report(Sev::Warning, "expression-syntax", format!("expression does not parse: {e:?}"));
                    }
                }
                _ => {}
            }
        }
    }
}

fn css<'a>(e: &'a HfElement, key: &str) -> &'a str {
    e.style.css_raw.get(key).map_or("", String::as_str)
}

fn set(value: &str) -> bool {
    !value.is_empty() && value != "none"
}

/// Whether the element paints something whose colour cannot be read from a single value.
fn busy_paint(e: &HfElement) -> bool {
    matches!(e.kind, HfElementKind::Video | HfElementKind::Image | HfElementKind::Svg)
        || set(css(e, "background-image"))
        || css(e, "background").contains("gradient(")
        || css(e, "background").contains("url(")
}

fn background_color(e: &HfElement) -> Option<[f64; 4]> {
    let value = match css(e, "background-color") {
        "" => css(e, "background"),
        v => v,
    };
    parse_color(value)
}

/// WCAG 2.x contrast ratio of two sRGB colours.
fn contrast(a: [f64; 4], b: [f64; 4]) -> f64 {
    let lum = |c: [f64; 4]| {
        let lin = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    };
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn check_layout(cx: &Ctx, out: &mut Vec<HfDiagnostic>) {
    let Some(doc) = cx.doc else { return };
    let (w, h) = (f64::from(doc.width), f64::from(doc.height));
    let tokens = cx.base_dir.map(frame_md::load_tokens).unwrap_or_default();
    let safe = rattlefx_engine::rt_core::hf_layout::action_safe_box(u64::from(doc.width), u64::from(doc.height));
    let margin = |side: &str, default_px: f64| {
        let token = doc.frame_tokens.get(side).or_else(|| tokens.get(side));
        token.and_then(|v| number(v.trim().trim_end_matches("px"))).unwrap_or(default_px)
    };
    let (top, bottom) = (margin("safe-area-top", safe.y as f64), margin("safe-area-bottom", safe.y as f64));
    let (left, right) = (margin("safe-area-left", safe.x as f64), margin("safe-area-right", safe.x as f64));
    let by_id: HashMap<&str, &HfElement> = doc.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    for (index, e) in doc.elements.iter().enumerate() {
        if e.lines.iter().all(|l| l.text.trim().is_empty()) {
            continue;
        }
        let chain: Vec<&HfElement> =
            std::iter::successors(Some(e), |c| c.parent.as_deref().and_then(|p| by_id.get(p).copied()))
                .take(doc.elements.len())
                .collect();
        if chain.iter().any(|c| css(c, "display") == "none" || css(c, "visibility") == "hidden") {
            continue;
        }
        let node = cx.dom.find_by_key(&e.id);
        let report = |code: &str, sev, message: String| {
            let mut d = match node {
                Some(n) => cx.at(sev, code, n, None, message),
                None => diag(sev, code, message),
            };
            d.element_id = Some(e.id.clone());
            d
        };
        let size = e.style.font_size.unwrap_or(16.0);
        if size < 16.0 * w.min(h) / 1080.0 {
            out.push(report("tiny-text", Sev::Info, format!("{size}px text is hard to read in video")));
        }
        // Layout boxes ignore transforms and motion, so moved text cannot be judged against the margin.
        let moved = chain.iter().any(|c| {
            set(css(c, "transform"))
                || set(css(c, "translate"))
                || c.keyframes.iter().any(|k| matches!(k.property.as_str(), "x" | "y" | "xPercent" | "yPercent"))
        });
        let outside = e.lines.iter().any(|l| {
            l.x < left - 0.5
                || l.x + l.width > w - right + 0.5
                || l.baseline - size * 0.75 < top - 0.5
                || l.baseline > h - bottom + 0.5
        });
        if outside && !moved {
            out.push(report("text-outside-safe-area", Sev::Warning, "text extends outside the title-safe area".into()));
        }
        let recoloured =
            chain.iter().any(|c| c.keyframes.iter().any(|k| k.property.to_ascii_lowercase().contains("color")));
        if recoloured || chain.iter().any(|c| busy_paint(c) || set(css(c, "background-clip"))) {
            continue;
        }
        // A sibling painted underneath may be the real backdrop.
        let covered = doc.elements.iter().take(index).any(|o| {
            !chain.iter().any(|c| c.id == o.id)
                && (busy_paint(o) || background_color(o).is_some_and(|c| c[3] > 0.0))
                && o.rect.x < e.rect.x + e.rect.width
                && e.rect.x < o.rect.x + o.rect.width
                && o.rect.y < e.rect.y + e.rect.height
                && e.rect.y < o.rect.y + o.rect.height
        });
        if covered {
            continue;
        }
        let backdrop = chain.iter().find_map(|c| background_color(c).filter(|b| b[3] > 0.0)).or_else(|| {
            let style = cx.root.and_then(|r| cx.dom.attr(r, "style"));
            parse_color(&doc.background).filter(|_| !style.is_some_and(|s| s.contains("gradient(")))
        });
        if let (Some(fg), Some(bg)) = (parse_color(css(e, "color")), backdrop)
            && fg[3] >= 0.999
            && bg[3] >= 0.999
        {
            let ratio = contrast(fg, bg);
            let needed = if size >= 24.0 { 3.0 } else { 4.5 };
            if ratio < needed {
                let msg = format!("text contrast {ratio:.2}:1 is below {needed}:1");
                out.push(report("low-contrast", Sev::Warning, msg));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp(body: &str) -> String {
        format!(
            r#"<html><body><div id="stage" data-composition-id="c" data-width="1920" data-height="1080">{body}</div></body></html>"#
        )
    }

    fn codes(html: &str) -> Vec<String> {
        lint(html, Some(Path::new("/nonexistent"))).into_iter().map(|d| d.code).collect()
    }

    fn check(bad: &str, good: &str, code: &str) {
        assert!(codes(&comp(bad)).iter().any(|c| c == code), "expected {code}: {:?}", codes(&comp(bad)));
        assert!(!codes(&comp(good)).iter().any(|c| c == code), "unexpected {code}");
    }

    #[test]
    fn document_shape() {
        assert_eq!(codes("  "), ["empty-html"]);
        assert!(codes("<div>x</div>").iter().any(|c| c == "root-missing-composition-id"));
        assert!(!codes(&comp("<div>x</div>")).iter().any(|c| c.starts_with("root-")));
    }

    #[test]
    fn timing_ids_and_media() {
        check(r#"<div data-duration="0"></div>"#, r#"<div data-duration="2"></div>"#, "invalid-data-duration");
        check(r#"<p id="a"></p><p id="a"></p>"#, r#"<p id="a"></p><p id="b"></p>"#, "duplicate-id");
        check(r#"<audio src="data:,"></audio>"#, r#"<audio id="a" src="data:,"></audio>"#, "media-missing-id");
        let clip = |id: &str, start: u8| {
            format!(r#"<div id="{id}" data-start="{start}" data-duration="2" data-track-index="1"></div>"#)
        };
        check(&(clip("a", 0) + &clip("b", 1)), &(clip("a", 0) + &clip("b", 2)), "overlapping-clips");
    }

    #[test]
    fn scripts() {
        let good = r#"<script>const t = gsap.timeline({paused:true}); window.__timelines["c"] = t;</script>"#;
        check("<script>gsap.timeline()</script>", good, "missing-timeline-registry");
        check("<script>gsap.timeline()</script>", good, "timeline-not-paused");
        check(r#"<script>window.__timelines["x"] = t;</script>"#, good, "timeline-id-mismatch");
        check("<script>a({repeat: -1})</script>", "<script>// repeat: -1\n</script>", "infinite-repeat");
    }

    #[test]
    fn assets_and_vfx() {
        check(r#"<img src="no.png">"#, r#"<a href="no.html">x</a>"#, "asset-missing");
        check(r#"<style>a{background:url("https://x/y.png")}</style>"#, "<style></style>", "external-asset");
        check(r#"<div data-blend-mode="nope"></div>"#, r#"<div data-blend-mode="screen"></div>"#, "unknown-blend-mode");
        check(r#"<div data-effect="{"></div>"#, "<div></div>", "invalid-effect-json");
        check(r#"<div data-keyframes="[1]"></div>"#, r#"<div data-keyframes="[]"></div>"#, "invalid-keyframes");
    }

    #[test]
    fn contrast_ratio() {
        let (black, white) = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
        assert!((contrast(black, white) - 21.0).abs() < 1e-9);
    }
}
