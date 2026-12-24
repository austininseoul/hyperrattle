//! `compositionContract.ts` parity: timing attributes, `data-start` references, deprecations.
//!
//! Time base (upstream `runtime/startResolver.ts`): a literal `data-start` is local to the owning
//! composition (nearest ancestor `[data-composition-id]`), whose origin is its start minus its
//! in-point. Plain timed wrappers do not offset their descendants. A reference start resolves to
//! the target's absolute end plus the offset, with no further host offset. Media carrying
//! `data-hf-media-start-basis="global"` keeps its literal start. A composition root without
//! `data-start` takes the start of the nearest timed or host ancestor.
use std::collections::HashMap;

use crate::api::{DiagnosticSeverity, HfDiagnostic};
use crate::dom::{Dom, NodeId, NodeKind};

fn clamp_playback_rate(rate: f64) -> f64 {
    if !rate.is_finite() || rate <= 0.0 {
        return rattlefx_engine::rt_core::hf_timeline::clamp_rate(0) as f64 / 1000.0;
    }
    let milli = (rate * 1000.0).round().clamp(0.0, u64::MAX as f64) as u64;
    let clamped_milli = rattlefx_engine::rt_core::hf_timeline::clamp_rate(milli);
    let clamped = (clamped_milli as f64) / 1000.0;
    if (rate - clamped).abs() < 1e-3 && (0.1..=5.0).contains(&rate) {
        rate
    } else {
        clamped
    }
}
const DEFAULT_IMAGE_SECONDS: f64 = 3.0;
const END_EPSILON: f64 = 1e-9;

/// Parsed `data-start` expression.
#[derive(Clone, Debug, PartialEq)]
pub enum StartExpr {
    Absolute(f64),
    /// `clip-id`, `clip-id + 0.5`, `clip-id - 0.25`: end of the referenced clip plus offset.
    Ref { id: String, offset: f64 },
}

fn number(raw: &str) -> Option<f64> {
    raw.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn is_ref_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

pub fn parse_start_expr(s: &str) -> Option<StartExpr> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(v) = number(s) {
        return Some(StartExpr::Absolute(v));
    }
    if is_ref_id(s) {
        return Some(StartExpr::Ref {
            id: s.to_string(),
            offset: 0.0,
        });
    }
    // The magnitude is the trailing `digits[.digits]`; the sign before it splits off the id.
    let digits = |c: char| c.is_ascii_digit();
    let mut head = s.trim_end_matches(digits);
    if head.len() == s.len() {
        return None;
    }
    if let Some(before_dot) = head.strip_suffix('.') {
        head = before_dot.trim_end_matches(digits);
    }
    let magnitude = number(s.get(head.len()..)?)?;
    let head = head.trim_end();
    let (id, sign) = match head.strip_suffix('+') {
        Some(id) => (id, 1.0),
        None => (head.strip_suffix('-')?, -1.0),
    };
    let id = id.trim();
    is_ref_id(id).then(|| StartExpr::Ref {
        id: id.to_string(),
        offset: sign * magnitude,
    })
}

/// Resolved window of one timed element.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipTiming {
    pub node: NodeId,
    /// Absolute composition seconds (parent composition / clip offsets already applied exactly as upstream does).
    pub start: f64,
    /// `None` when unauthored and not derivable.
    pub duration: Option<f64>,
    pub track_index: i32,
    pub trim_start: f64,
    /// Clamped to `0.1..=5.0`.
    pub playback_rate: f64,
    pub volume: f64,
}

fn is_media(dom: &Dom, n: NodeId) -> bool {
    matches!(dom.tag(n), "video" | "audio")
}

fn is_host(dom: &Dom, n: NodeId) -> bool {
    [
        "data-composition-id",
        "data-composition-src",
        "data-composition-file",
    ]
    .iter()
    .any(|a| dom.has_attr(n, a))
}

fn is_timed(dom: &Dom, n: NodeId) -> bool {
    is_media(dom, n)
        || is_host(dom, n)
        || [
            "data-start",
            "data-duration",
            "data-end",
            "data-track-index",
            "data-layer",
        ]
        .iter()
        .any(|a| dom.has_attr(n, a))
}

/// First valid non-negative in-point attribute.
fn in_point(dom: &Dom, n: NodeId) -> f64 {
    ["data-trim-start", "data-playback-start", "data-media-start"]
        .iter()
        .find_map(|a| dom.attr(n, a).and_then(number).filter(|v| *v >= 0.0))
        .unwrap_or(0.0)
}

/// Like `parseFloat`: the longest numeric prefix (`"2x"` is 2).
fn leading_number(raw: &str) -> Option<f64> {
    let raw = raw.trim_start();
    let end = raw
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | 'e' | 'E')))
        .unwrap_or(raw.len());
    (1..=end)
        .rev()
        .find_map(|len| raw.get(..len).and_then(number))
}

fn authored_rate(dom: &Dom, n: NodeId) -> f64 {
    dom.attr(n, "data-playback-rate")
        .and_then(leading_number)
        .filter(|v| *v > 0.0)
        .unwrap_or(1.0)
}

fn diagnostic(
    dom: &Dom,
    n: NodeId,
    severity: DiagnosticSeverity,
    code: &str,
    attribute: &str,
    message: String,
) -> HfDiagnostic {
    let span = dom.nodes.get(n).and_then(|node| match &node.kind {
        NodeKind::Element(e) => e
            .attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(attribute))
            .and_then(|a| a.value_span),
        _ => None,
    });
    HfDiagnostic {
        severity,
        code: code.to_string(),
        message,
        element_id: Some(dom.element_key(n)),
        attribute: Some(attribute.to_string()),
        span,
    }
}

struct Index {
    /// Elements outside `<template>`, in document order.
    order: Vec<NodeId>,
    /// Owning composition (nearest strict ancestor with `data-composition-id`).
    scope: HashMap<NodeId, NodeId>,
    /// Nearest strict ancestor that is timed by `data-start` or hosts a composition.
    timing_parent: HashMap<NodeId, NodeId>,
    scoped_ids: HashMap<(Option<NodeId>, String), NodeId>,
    ids: HashMap<String, NodeId>,
    composition_ids: HashMap<String, NodeId>,
}

fn index(dom: &Dom) -> Index {
    let mut idx = Index {
        order: Vec::new(),
        scope: HashMap::new(),
        timing_parent: HashMap::new(),
        scoped_ids: HashMap::new(),
        ids: HashMap::new(),
        composition_ids: HashMap::new(),
    };
    let mut stack: Vec<(NodeId, Option<NodeId>, Option<NodeId>)> = vec![(0, None, None)];
    let mut visited = 0usize;
    while let Some((n, mut scope, mut timing_parent)) = stack.pop() {
        visited += 1;
        let Some(node) = dom.nodes.get(n) else {
            continue;
        };
        if visited > dom.nodes.len() {
            break;
        }
        if matches!(node.kind, NodeKind::Element(_)) {
            if dom.tag(n) == "template" {
                continue;
            }
            idx.order.push(n);
            if let Some(s) = scope {
                idx.scope.insert(n, s);
            }
            if let Some(p) = timing_parent {
                idx.timing_parent.insert(n, p);
            }
            if let Some(id) = dom.attr(n, "id") {
                idx.ids.entry(id.to_string()).or_insert(n);
                idx.scoped_ids.entry((scope, id.to_string())).or_insert(n);
            }
            if dom.has_attr(n, "data-start") || is_host(dom, n) {
                timing_parent = Some(n);
            }
            if let Some(id) = dom.attr(n, "data-composition-id") {
                idx.composition_ids.entry(id.to_string()).or_insert(n);
                scope = Some(n);
            }
        }
        stack.extend(
            node.children
                .iter()
                .rev()
                .map(|&c| (c, scope, timing_parent)),
        );
    }
    idx
}

struct Resolver<'a> {
    dom: &'a Dom,
    idx: Index,
    media_duration: &'a dyn Fn(NodeId) -> Option<f64>,
    starts: HashMap<NodeId, f64>,
    diagnostics: Vec<HfDiagnostic>,
}

impl Resolver<'_> {
    fn error(&mut self, n: NodeId, code: &str, message: String) {
        let d = diagnostic(
            self.dom,
            n,
            DiagnosticSeverity::Error,
            code,
            "data-start",
            message,
        );
        self.diagnostics.push(d);
    }

    fn expr(&self, n: NodeId) -> Option<StartExpr> {
        self.dom.attr(n, "data-start").and_then(parse_start_expr)
    }

    fn target(&self, from: NodeId, id: &str) -> Option<NodeId> {
        let scope = self.idx.scope.get(&from).copied();
        self.idx
            .scoped_ids
            .get(&(scope, id.to_string()))
            .or_else(|| self.idx.ids.get(id))
            .or_else(|| self.idx.composition_ids.get(id))
            .copied()
    }

    fn inherited_host(&self, n: NodeId) -> Option<NodeId> {
        if !self.dom.has_attr(n, "data-composition-id") || self.expr(n).is_some() {
            return None;
        }
        self.idx.timing_parent.get(&n).copied()
    }

    /// Nodes whose start must be known before `n`'s.
    fn dependencies(&self, n: NodeId) -> Vec<NodeId> {
        let mut deps = Vec::new();
        if let Some(scope) = self.idx.scope.get(&n) {
            deps.push(*scope);
        }
        if let Some(host) = self.inherited_host(n) {
            deps.push(host);
        }
        if let Some(StartExpr::Ref { id, .. }) = self.expr(n)
            && let Some(target) = self.target(n, &id)
        {
            deps.push(target);
        }
        deps
    }

    /// Absolute time of local zero of the composition owning `n`.
    fn origin(&self, n: NodeId) -> f64 {
        let Some(&scope) = self.idx.scope.get(&n) else {
            return 0.0;
        };
        let host = self.inherited_host(scope).unwrap_or(scope);
        self.starts.get(&scope).copied().unwrap_or(0.0) - in_point(self.dom, host)
    }

    fn label(&self, n: NodeId) -> String {
        self.dom
            .attr(n, "id")
            .map_or_else(|| self.dom.element_key(n), str::to_string)
    }

    /// Depth-first over dependencies with an explicit stack, so long chains cannot overflow.
    fn resolve(&mut self, root: NodeId) {
        if self.starts.contains_key(&root) {
            return;
        }
        let mut stack = vec![(root, self.dependencies(root))];
        let mut on_stack = HashMap::from([(root, 0usize)]);
        while let Some((n, deps)) = stack.last_mut() {
            let n = *n;
            let Some(dep) = deps.pop() else {
                stack.pop();
                on_stack.remove(&n);
                if !self.starts.contains_key(&n) {
                    let start = self.compute(n);
                    self.starts.insert(n, start);
                }
                continue;
            };
            if self.starts.contains_key(&dep) {
                continue;
            }
            if let Some(&at) = on_stack.get(&dep) {
                let mut chain: Vec<String> = stack
                    .iter()
                    .skip(at)
                    .map(|(c, _)| self.label(*c))
                    .collect();
                chain.push(self.label(dep));
                let message = format!("data-start reference cycle: {}", chain.join(" -> "));
                self.error(n, "start-cycle", message);
                let origin = self.origin(n);
                self.starts.insert(n, origin);
                continue;
            }
            on_stack.insert(dep, stack.len());
            let next = self.dependencies(dep);
            stack.push((dep, next));
        }
    }

    fn compute(&mut self, n: NodeId) -> f64 {
        let origin = self.origin(n);
        let raw = self.dom.attr(n, "data-start").unwrap_or("").trim();
        match self.expr(n) {
            None => {
                if !raw.is_empty() {
                    let message = format!("invalid data-start `{raw}`");
                    self.error(n, "start-invalid", message);
                }
                match self.inherited_host(n) {
                    Some(host) => self.starts.get(&host).copied().unwrap_or(origin),
                    None => origin,
                }
            }
            Some(StartExpr::Absolute(v)) => {
                let global = is_media(self.dom, n)
                    && self
                        .dom
                        .attr(n, "data-hf-media-start-basis")
                        .is_some_and(|b| b.trim().eq_ignore_ascii_case("global"));
                v.max(0.0) + if global { 0.0 } else { origin }
            }
            Some(StartExpr::Ref { id, offset }) => {
                let Some(target) = self.target(n, &id) else {
                    let message = format!("data-start references unknown id `{id}`");
                    self.error(n, "start-ref-missing", message);
                    return origin;
                };
                let Some(&start) = self.starts.get(&target) else {
                    return origin;
                };
                let Some(duration) = self.duration(target, start) else {
                    let message = format!("data-start references `{id}`, which has no duration");
                    self.error(n, "start-invalid", message);
                    return origin;
                };
                (start + duration + offset).max(origin.min(0.0))
            }
        }
    }

    /// `data-duration`, else legacy `data-end`.
    fn authored_duration(&self, n: NodeId, start: f64) -> Option<f64> {
        let positive = |v: &f64| *v > 0.0;
        if let Some(raw) = self.dom.attr(n, "data-duration") {
            return number(raw).filter(positive);
        }
        let end = self.dom.attr(n, "data-end").and_then(number)?;
        let local_media = is_media(self.dom, n)
            && !self
                .dom
                .attr(n, "data-hf-media-start-basis")
                .is_some_and(|b| b.trim().eq_ignore_ascii_case("global"));
        let base = if local_media {
            start - self.origin(n)
        } else {
            start
        };
        Some(end - base).filter(positive)
    }

    fn duration(&self, n: NodeId, start: f64) -> Option<f64> {
        if let Some(d) = self.authored_duration(n, start) {
            return Some(d);
        }
        let natural = || (self.media_duration)(n).filter(|d| d.is_finite() && *d > 0.0);
        if is_media(self.dom, n) {
            let rate = clamp_playback_rate(authored_rate(self.dom, n));
            return natural()
                .map(|d| (d - in_point(self.dom, n)) / rate)
                .filter(|d| *d > 0.0);
        }
        if self.dom.tag(n) == "img" {
            let timed =
                self.dom.has_attr(n, "data-start") || self.dom.has_attr(n, "data-track-index");
            return timed.then_some(DEFAULT_IMAGE_SECONDS);
        }
        is_host(self.dom, n).then(natural).flatten()
    }

    /// Validates the non-`start` attributes of `n` and builds its window.
    fn clip(&mut self, n: NodeId) -> ClipTiming {
        let dom = self.dom;
        let start = self.starts.get(&n).copied().unwrap_or(0.0);
        let local_start = start - self.origin(n);
        let mut warn = |code: &str, attribute: &str, message: String| {
            self.diagnostics.push(diagnostic(
                dom,
                n,
                DiagnosticSeverity::Warning,
                code,
                attribute,
                message,
            ));
        };
        let duration_raw = dom.attr(n, "data-duration");
        if let Some(raw) = duration_raw
            && number(raw).is_none_or(|v| v < 0.0)
        {
            warn(
                "duration-invalid",
                "data-duration",
                format!("invalid data-duration `{raw}`"),
            );
        }
        if let Some(raw) = dom.attr(n, "data-end") {
            let end = number(raw);
            let consistent = duration_raw
                .and_then(number)
                .zip(end)
                .is_some_and(|(d, e)| (start + d - e).abs() <= END_EPSILON);
            if !consistent {
                warn(
                    "deprecated-attribute",
                    "data-end",
                    "data-end is deprecated; use data-duration".to_string(),
                );
            }
            if duration_raw.is_none() && end.is_none_or(|e| e < local_start) {
                warn(
                    "end-invalid",
                    "data-end",
                    format!("data-end `{raw}` is not a time after the start"),
                );
            }
        }
        let layer = dom.attr(n, "data-layer");
        if layer.is_some() {
            warn(
                "deprecated-attribute",
                "data-layer",
                "data-layer is deprecated; use data-track-index".to_string(),
            );
        }
        let track = dom
            .attr(n, "data-track-index")
            .map(|v| ("data-track-index", v))
            .or(layer.map(|v| ("data-layer", v)));
        let track_index = track.map_or(0, |(attribute, raw)| {
            match number(raw)
                .filter(|v| v.fract() == 0.0 && v.abs() <= f64::from(i32::MAX))
            {
                Some(v) => v as i32,
                None => {
                    warn(
                        "track-index-invalid",
                        attribute,
                        format!("track index `{raw}` is not an integer"),
                    );
                    0
                }
            }
        });
        let authored = authored_rate(dom, n);
        let playback_rate = clamp_playback_rate(authored);
        if playback_rate != authored {
            warn(
                "playback-rate-clamped",
                "data-playback-rate",
                format!("playback rate {authored} clamped to {playback_rate}"),
            );
        }
        ClipTiming {
            node: n,
            start,
            duration: self.duration(n, start),
            track_index,
            trim_start: in_point(dom, n),
            playback_rate,
            volume: dom
                .attr(n, "data-volume")
                .and_then(number)
                .map_or(1.0, |v| v.max(0.0)),
        }
    }

    /// Hosts with an in-point cut what they hold to their own window.
    fn cut_to_hosts(&self, clip: &mut ClipTiming) {
        let mut current = clip.node;
        // The timing-parent chain strictly ascends the tree, so it terminates.
        while let Some(&host) = self.idx.timing_parent.get(&current) {
            current = host;
            if !is_host(self.dom, host)
                || self.inherited_host(host).is_some()
                || in_point(self.dom, host) <= 0.0
            {
                continue;
            }
            let Some(&slot_start) = self.starts.get(&host) else {
                continue;
            };
            let slot_end = self
                .authored_duration(host, slot_start)
                .map(|d| slot_start + d);
            let end = clip.duration.map(|d| clip.start + d);
            let start = clip.start.max(slot_start);
            if is_media(self.dom, clip.node) || is_host(self.dom, clip.node) {
                clip.trim_start += (start - clip.start) * clip.playback_rate;
            }
            clip.start = start;
            clip.duration = match (end, slot_end) {
                (Some(a), Some(b)) => Some((a.min(b) - start).max(0.0)),
                (a, b) => a.or(b).map(|e| (e - start).max(0.0)),
            };
        }
    }
}

/// Resolves every timed element under `root`. `media_duration(node)` supplies natural lengths for media without
/// `data-duration`. Invalid / missing / cyclic references produce error diagnostics (code `start-cycle`,
/// `start-ref-missing`, `start-invalid`) with attribute value spans and fall back to 0. Legacy
/// `data-end` / `data-layer` are honoured with `deprecated-attribute` warnings.
pub fn resolve_timings(
    dom: &Dom,
    root: NodeId,
    media_duration: &dyn Fn(NodeId) -> Option<f64>,
) -> (Vec<ClipTiming>, Vec<HfDiagnostic>) {
    let mut resolver = Resolver {
        dom,
        idx: index(dom),
        media_duration,
        starts: HashMap::new(),
        diagnostics: Vec::new(),
    };
    // `order` is a pre-order walk, so parents are classified before their children.
    let mut inside = std::collections::HashSet::from([root]);
    let mut nodes = Vec::new();
    for &n in &resolver.idx.order {
        if n != root && dom.parent(n).is_some_and(|p| inside.contains(&p)) {
            inside.insert(n);
            if is_timed(dom, n) {
                nodes.push(n);
            }
        }
    }
    let mut clips = Vec::with_capacity(nodes.len());
    for n in nodes {
        resolver.resolve(n);
        let mut clip = resolver.clip(n);
        resolver.cut_to_hosts(&mut clip);
        clips.push(clip);
    }
    (clips, resolver.diagnostics)
}

/// The composition root: first `[data-composition-id]` outside `<template>`, else `#stage`, else body's
/// first element.
pub fn composition_root(dom: &Dom) -> Option<NodeId> {
    let idx = index(dom);
    idx.order
        .iter()
        .copied()
        .find(|&n| dom.has_attr(n, "data-composition-id"))
        .or_else(|| idx.ids.get("stage").copied())
        .or_else(|| {
            let body = idx.order.iter().copied().find(|&n| dom.tag(n) == "body")?;
            idx.order
                .iter()
                .copied()
                .find(|&n| dom.parent(n) == Some(body))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(html: &str) -> (Dom, Vec<ClipTiming>, Vec<HfDiagnostic>) {
        let dom = Dom::parse(html);
        let root = composition_root(&dom).unwrap_or(0);
        let (clips, diags) = resolve_timings(&dom, root, &|_| Some(10.0));
        (dom, clips, diags)
    }

    fn clip<'a>(dom: &Dom, clips: &'a [ClipTiming], id: &str) -> Option<&'a ClipTiming> {
        clips.iter().find(|c| dom.attr(c.node, "id") == Some(id))
    }

    fn window(dom: &Dom, clips: &[ClipTiming], id: &str) -> Option<(f64, Option<f64>)> {
        clip(dom, clips, id).map(|c| (c.start, c.duration))
    }

    #[test]
    fn start_expression_grammar() {
        let r = |id: &str, offset| {
            Some(StartExpr::Ref {
                id: id.into(),
                offset,
            })
        };
        assert_eq!(parse_start_expr("clip-1"), r("clip-1", 0.0));
        assert_eq!(parse_start_expr(" clip-1 - 0.25 "), r("clip-1", -0.25));
        assert_eq!(parse_start_expr("clip-1+0.5"), r("clip-1", 0.5));
        assert_eq!(parse_start_expr("a + .5"), r("a", 0.5));
        assert_eq!(parse_start_expr("-2"), Some(StartExpr::Absolute(-2.0)));
        assert_eq!(parse_start_expr("1.5s"), r("1.5s", 0.0));
        assert_eq!(parse_start_expr("a b"), None);
        assert_eq!(parse_start_expr("é + 1"), None);
    }

    #[test]
    fn references_and_composition_offsets() {
        let (dom, clips, diags) = run(
            r#"<div data-composition-id="main"><div id="a" data-start="1" data-duration="2"><p id="p" data-start="1"></p></div>
<div id="sub" data-composition-id="s" data-start="a + 1" data-duration="9"><p id="in" data-start="2" data-duration="1"></p></div>
<p id="after" data-start="in - 0.5" data-duration="1"></p></div>"#,
        );
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(window(&dom, &clips, "p"), Some((1.0, None)));
        assert_eq!(window(&dom, &clips, "sub"), Some((4.0, Some(9.0))));
        assert_eq!(window(&dom, &clips, "in"), Some((6.0, Some(1.0))));
        assert_eq!(window(&dom, &clips, "after"), Some((6.5, Some(1.0))));
    }

    #[test]
    fn host_in_point_shifts_and_cuts_children() {
        let (dom, clips, _) = run(
            r#"<div data-composition-id="main"><div data-composition-id="s" data-start="5" data-duration="4" data-media-start="2">
<video id="v" data-start="0" data-duration="10"></video></div></div>"#,
        );
        assert_eq!(window(&dom, &clips, "v"), Some((5.0, Some(4.0))));
        assert_eq!(clip(&dom, &clips, "v").map(|c| c.trim_start), Some(2.0));
    }

    #[test]
    fn cycle_lists_chain() {
        let (_, _, diags) = run(
            r#"<div data-composition-id="m"><p id="a" data-start="b" data-duration="1"></p><p id="b" data-start="a" data-duration="1"></p></div>"#,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "start-cycle");
        assert!(diags[0].message.ends_with("a -> b -> a"), "{}", diags[0].message);
    }

    #[test]
    fn long_chain_does_not_overflow() {
        let mut html = String::from(r#"<div data-composition-id="m">"#);
        for i in (1..10_000).rev() {
            html.push_str(&format!(
                r#"<p id="c{i}" data-start="c{}" data-duration="1"></p>"#,
                i - 1
            ));
        }
        html.push_str(r#"<p id="c0" data-start="0" data-duration="1"></p></div>"#);
        let (dom, clips, diags) = run(&html);
        assert!(diags.is_empty());
        assert_eq!(window(&dom, &clips, "c9999"), Some((9999.0, Some(1.0))));
    }

    #[test]
    fn missing_reference_and_unknown_duration() {
        let html = r#"<div data-composition-id="m"><p id="x" data-start="nope"></p><p id="t" data-start="0"></p><p data-start="t"></p></div>"#;
        let (_, _, diags) = run(html);
        let codes: Vec<&str> = diags.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["start-ref-missing", "start-invalid"]);
        let span = diags[0].span.and_then(|(a, b)| html.get(a..b));
        assert_eq!(span, Some("nope"));
    }

    #[test]
    fn legacy_and_media_attributes() {
        let (dom, clips, diags) = run(
            r#"<div data-composition-id="m"><p id="a" data-start="1" data-end="4" data-layer="3"></p>
<p id="b" data-start="1" data-duration="2" data-end="9" data-layer="3" data-track-index="1"></p>
<video id="v" data-start="0" data-media-start="2" data-playback-rate="8x"></video></div>"#,
        );
        assert_eq!(window(&dom, &clips, "a"), Some((1.0, Some(3.0))));
        assert_eq!(window(&dom, &clips, "b"), Some((1.0, Some(2.0))));
        assert_eq!(clip(&dom, &clips, "a").map(|c| c.track_index), Some(3));
        assert_eq!(clip(&dom, &clips, "b").map(|c| c.track_index), Some(1));
        let v = clip(&dom, &clips, "v");
        assert_eq!(
            v.map(|c| (c.playback_rate, c.trim_start, c.duration, c.volume)),
            Some((5.0, 2.0, Some(1.6), 1.0))
        );
        let count = |code: &str| diags.iter().filter(|d| d.code == code).count();
        assert_eq!(count("deprecated-attribute"), 4);
        assert_eq!(count("playback-rate-clamped"), 1);
    }
}
