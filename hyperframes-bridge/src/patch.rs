//! Lossless HTML patching and project -> HTML emission.
//!
//! Every edit is a set of byte-span splices on the original string, so bytes outside the touched
//! attribute, declaration or text run are preserved exactly.
use std::cmp::Ordering;

use rattlefx_engine::model::{
    BezierPath, BlendMode, Comp, FillRule, FootageKind, KeyInterp, Layer, LayerKind, LightKind, LineCap, LineJoin, MaskMode, Project,
    ProjectItem, PropValue, Property, ShapeItem, ShapeTransform, TextAlign, TextDocument, TrackMatteType,
};
use serde_json::{Map, Value, json};

use crate::anim::canonical_property;
use crate::api::{BridgeError, CompositionDocument, HfEffectSpec, HfElement, HfKeyframeSpec, HtmlPatchOp, compile_html_to_project, parse_html};
use crate::css::color::format_color;
use crate::css::parser::{Declaration, parse_declarations, parse_stylesheet};
use crate::dom::serialize::{escape_attr, escape_text};
use crate::dom::tokenizer::decode_entities;
use crate::dom::{Dom, ElementData, NodeId, NodeKind, Span};
use crate::parser::contract::composition_root;
use crate::vfx::effects::{effect_to_spec, effects_to_json, parse_effect_json, parse_fx_shorthand};
use crate::vfx::masks::{blend_mode_slug, parse_blend_mode};
use crate::vfx::styles::layer_style_to_json;

type Res<T> = Result<T, BridgeError>;

/// Keys closer than this are the same key.
const KEY_EPS: f64 = 1e-4;

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("invalid-value", message)
}

fn not_found(id: &str) -> BridgeError {
    BridgeError::new("element-not-found", format!("no element `{id}`"))
}

/// Shortest decimal form, rounded to 1e-6.
fn num(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    let r = if r.is_finite() { r } else { v };
    if r == 0.0 { "0".to_string() } else { format!("{r}") }
}

fn px(v: f64) -> String {
    format!("{}px", num(v))
}

fn finite(v: Option<f64>, what: &str) -> Res<()> {
    match v {
        Some(v) if !v.is_finite() => Err(invalid(format!("{what} must be finite"))),
        _ => Ok(()),
    }
}

fn non_negative(v: Option<f64>, what: &str) -> Res<()> {
    finite(v, what)?;
    match v {
        Some(v) if v < 0.0 => Err(invalid(format!("{what} must not be negative"))),
        _ => Ok(()),
    }
}

fn leading_ws(s: &str) -> usize {
    s.len() - s.trim_start().len()
}

fn trailing_ws(s: &str) -> &str {
    &s[s.trim_end().len()..]
}

/// Parsed source plus pending `(range, replacement)` edits.
struct Splices<'a> {
    html: &'a str,
    dom: Dom,
    edits: Vec<(Span, String)>,
}

impl<'a> Splices<'a> {
    fn new(html: &'a str) -> Self {
        Self { html, dom: Dom::parse(html), edits: Vec::new() }
    }

    fn find(&self, id: &str) -> Res<NodeId> {
        self.dom
            .find_by_key(id)
            .filter(|&n| self.dom.element(n).is_some_and(|e| e.start_tag.is_some()))
            .ok_or_else(|| not_found(id))
    }

    fn root(&self) -> Res<NodeId> {
        composition_root(&self.dom).ok_or_else(|| BridgeError::new("element-not-found", "no composition root"))
    }

    fn el(&self, n: NodeId) -> Res<&ElementData> {
        self.dom.element(n).ok_or_else(|| BridgeError::new("element-not-found", "not an element"))
    }

    fn src(&self, s: Span) -> &'a str {
        self.html.get(s.0..s.1).unwrap_or("")
    }

    fn replace(&mut self, span: Span, text: impl Into<String>) {
        let text = text.into();
        if self.src(span) != text {
            self.edits.push((span, text));
        }
    }

    /// Edits are applied in source order via the AnTT-verified `rt_core::hf_html_patch` kernel;
    /// overlapping or invalid spans are dropped deterministically.
    fn finish(mut self) -> String {
        use rattlefx_engine::rt_core::hf_html_patch::{
            Patch as RtPatch, apply_patches, patches_new_len, patches_valid, span_valid,
        };
        self.edits.sort_by_key(|(s, _)| *s);
        let doc_bytes = self.html.as_bytes();
        let doc_len = doc_bytes.len() as u64;
        let mut rt_patches: Vec<RtPatch> = Vec::with_capacity(self.edits.len());
        let mut repl_bytes: Vec<u8> = Vec::new();
        let mut at: usize = 0;
        for ((a, b), text) in &self.edits {
            if *a < at
                || !span_valid(*a as u64, *b as u64, doc_len)
                || self.html.get(*a..*b).is_none()
            {
                continue;
            }
            rt_patches.push(RtPatch {
                start: *a as u64,
                end: *b as u64,
                replacement_len: text.len() as u64,
            });
            repl_bytes.extend_from_slice(text.as_bytes());
            at = *b;
        }
        if rt_patches.is_empty() {
            return self.html.to_string();
        }
        if patches_valid(&rt_patches, doc_len)
            && let Some(new_len) = patches_new_len(&rt_patches, doc_len)
        {
            let mut out_bytes = vec![0u8; new_len as usize];
            if let Some(written) = apply_patches(doc_bytes, &rt_patches, &repl_bytes, &mut out_bytes)
                && let Ok(text) = String::from_utf8(out_bytes[..written].to_vec())
            {
                return text;
            }
        }
        self.html.to_string()
    }

    /// End of the last attribute (or tag name) and the separator used before it.
    fn insertion_point(&self, n: NodeId) -> Res<(usize, String)> {
        let e = self.el(n)?;
        let (start, _) = e.start_tag.ok_or_else(|| not_found(&e.tag))?;
        let name_end = start + 1 + e.raw_tag.len();
        let Some((a, b)) = e.attrs.iter().filter_map(|a| a.span).max() else {
            return Ok((name_end, " ".to_string()));
        };
        let ws = trailing_ws(self.src((name_end, a)));
        Ok((b, if ws.contains('\n') { ws.to_string() } else { " ".to_string() }))
    }

    fn set_attr(&mut self, n: NodeId, name: &str, value: Option<&str>) -> Res<()> {
        self.set_attr_quoted(n, name, value, '"')
    }

    /// `quote` applies to inserted attributes only; existing quoting is kept.
    fn set_attr_quoted(&mut self, n: NodeId, name: &str, value: Option<&str>, quote: char) -> Res<()> {
        let e = self.el(n)?;
        let existing = e.attrs.iter().find(|a| a.name.eq_ignore_ascii_case(name)).cloned();
        match (existing, value) {
            (None, None) => {}
            (Some(a), None) => {
                if let Some((s, end)) = a.span {
                    let ws = trailing_ws(self.src((0, s))).len();
                    self.edits.push(((s - ws, end), String::new()));
                }
            }
            (Some(a), Some(v)) => {
                if a.value == v && a.value_span.is_some() {
                    return Ok(());
                }
                match (a.span, a.value_span, a.quote) {
                    (_, Some(vs), Some(q)) => self.edits.push((vs, escape_attr(v, q))),
                    (_, Some(vs), None) => {
                        let plain = !v.is_empty()
                            && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'#' | b'%'));
                        let text = if plain { v.to_string() } else { format!("{quote}{}{quote}", escape_attr(v, quote)) };
                        self.edits.push((vs, text));
                    }
                    (Some((_, end)), None, _) => {
                        self.edits.push(((end, end), format!("={quote}{}{quote}", escape_attr(v, quote))));
                    }
                    _ => {}
                }
            }
            (None, Some(v)) => {
                let (at, sep) = self.insertion_point(n)?;
                self.edits.push(((at, at), format!("{sep}{name}={quote}{}{quote}", escape_attr(v, quote))));
            }
        }
        Ok(())
    }

    /// Sets / removes inline declarations, leaving every other byte of the attribute alone.
    fn set_style(&mut self, n: NodeId, changes: &[(String, Option<String>)]) -> Res<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let e = self.el(n)?;
        let attr = e.attrs.iter().find(|a| a.name.eq_ignore_ascii_case("style")).cloned();
        if let Some(a) = &attr
            && let (Some(span), Some(q)) = (a.value_span, a.quote)
        {
            let raw = self.src(span);
            let new = edit_declarations(raw, changes, |v| escape_attr(v, q));
            if new.trim().is_empty() {
                return if raw.trim().is_empty() { Ok(()) } else { self.set_attr(n, "style", None) };
            }
            self.replace(span, new);
            return Ok(());
        }
        let old = attr.as_ref().map_or("", |a| a.value.as_str());
        let new = edit_declarations(old, changes, str::to_string);
        if new.trim().is_empty() {
            return if attr.is_some() && !old.is_empty() { self.set_attr(n, "style", None) } else { Ok(()) };
        }
        self.set_attr(n, "style", Some(&new))
    }

    /// `(source offset, css)` of every `<style>`.
    fn style_blocks(&self) -> Vec<(usize, &'a str)> {
        self.dom
            .descendants(0)
            .into_iter()
            .filter_map(|n| {
                let e = self.dom.element(n).filter(|e| e.tag == "style")?;
                let start = e.start_tag?.1;
                let end = e.end_tag.map(|t| t.0).or(self.dom.nodes.get(n)?.span.map(|s| s.1))?;
                Some((start, self.html.get(start..end)?))
            })
            .collect()
    }
}

/// Same-length copy of an attribute value in which entities are replaced by the character they
/// denote (space padded), so CSS spans map 1:1 onto the raw bytes.
fn mask_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let len = rest.bytes().take(40).position(|b| b == b';').map_or(1, |e| e + 1);
        let entity = rest.get(..len).unwrap_or("&");
        let decoded = decode_entities(entity);
        let c = decoded.chars().next().filter(|c| c.is_ascii() && decoded.len() == 1 && entity.len() > 1);
        if let Some(c) = c {
            out.push(c);
            out.extend(std::iter::repeat_n(' ', entity.len() - 1));
            rest = &rest[entity.len()..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Declaration that wins the cascade within one block.
fn winning<'d>(decls: &'d [Declaration], name: &str) -> Option<&'d Declaration> {
    let named = || decls.iter().rev().filter(|d| d.name == name);
    named().find(|d| d.important).or_else(|| named().next())
}

fn edit_declarations(raw: &str, changes: &[(String, Option<String>)], escape: impl Fn(&str) -> String) -> String {
    let mut css = raw.to_string();
    for (name, value) in changes {
        let decls = parse_declarations(&mask_entities(&css));
        match value {
            None => {
                for d in decls.iter().rev().filter(|d| d.name == *name) {
                    let (a, b) = d.span;
                    let (Some(head), Some(tail)) = (css.get(..a), css.get(b..)) else { continue };
                    let ws = leading_ws(tail);
                    let after = tail.get(ws..).and_then(|t| t.strip_prefix(';'));
                    let (head, tail) = match after {
                        Some(t) if t.trim().is_empty() => (head.trim_end(), t),
                        Some(t) => (head, t.trim_start()),
                        None => (head.trim_end(), tail),
                    };
                    css = format!("{head}{tail}");
                }
            }
            Some(v) => {
                let text = escape(v);
                if let Some(d) = winning(&decls, name) {
                    let (a, b) = d.value_span;
                    let same = css.get(a..b).is_some_and(|old| old == text || decode_entities(old) == *v);
                    if !same && css.is_char_boundary(a) && css.is_char_boundary(b) && a <= b {
                        css.replace_range(a..b, &text);
                    }
                } else {
                    let body = css.trim_end();
                    let tail = trailing_ws(&css).to_string();
                    let closed = body.ends_with(';') || body.is_empty();
                    let line = decls.last().map_or("", |d| trailing_ws(css.get(..d.span.0).unwrap_or("")));
                    let sep = match (body.is_empty(), line.contains('\n')) {
                        (true, _) => "",
                        (_, true) => line,
                        _ => " ",
                    };
                    let (semi, end) = if closed && !body.is_empty() { ("", ";") } else if closed { ("", "") } else { (";", "") };
                    css = format!("{body}{semi}{sep}{name}: {text}{end}{tail}");
                }
            }
        }
    }
    css
}

/// Applies one edit; see [`HtmlPatchOp`].
pub fn apply_patch(html: &str, op: &HtmlPatchOp) -> Result<String, BridgeError> {
    let mut s = Splices::new(html);
    match op {
        HtmlPatchOp::SetTiming { element_id, start, duration, track_index } => {
            finite(*start, "start")?;
            non_negative(*duration, "duration")?;
            let n = s.find(element_id)?;
            set_timing(&mut s, n, *start, *duration, *track_index)?;
        }
        HtmlPatchOp::SetTransform { element_id, x, y, width, height, rotation, scale_x, scale_y, opacity } => {
            for (v, what) in [(x, "x"), (y, "y"), (rotation, "rotation"), (scale_x, "scale_x"), (scale_y, "scale_y")] {
                finite(*v, what)?;
            }
            non_negative(*width, "width")?;
            non_negative(*height, "height")?;
            finite(*opacity, "opacity")?;
            if opacity.is_some_and(|o| !(0.0..=1.0).contains(&o)) {
                return Err(invalid("opacity must be within 0..=1"));
            }
            let n = s.find(element_id)?;
            let mut changes = box_changes(&s, n, [*x, *y, *width, *height])?;
            changes.extend(transform_change(&s, n, *rotation, *scale_x, *scale_y)?);
            changes.extend(opacity.map(|o| ("opacity".to_string(), Some(num(o)))));
            s.set_style(n, &changes)?;
        }
        HtmlPatchOp::SetText { element_id, text } => {
            let n = s.find(element_id)?;
            set_text(&mut s, n, text)?;
        }
        HtmlPatchOp::SetStyle { element_id, property, value } => {
            let n = s.find(element_id)?;
            let change = style_change(property, value)?;
            s.set_style(n, &[change])?;
        }
        HtmlPatchOp::AddEffect { element_id, effect } => {
            if effect.effect_id.trim().is_empty() {
                return Err(invalid("effect_id is empty"));
            }
            let n = s.find(element_id)?;
            let mut effects = data_effects(&s, n)?;
            effects.push(effect.clone());
            s.set_attr_quoted(n, "data-effect", Some(&effects_to_json(&effects)), '\'')?;
        }
        HtmlPatchOp::UpdateEffectParam { element_id, effect_index, param, value } => {
            let n = s.find(element_id)?;
            edit_effect(&mut s, n, *effect_index, |effects, i| {
                if let Some(e) = effects.get_mut(i) {
                    let fold = |k: &str| k.replace(['-', '_', ' '], "").to_ascii_lowercase();
                    let key = e.params.keys().find(|k| fold(k) == fold(param)).cloned();
                    e.params.insert(key.unwrap_or_else(|| param.clone()), value.clone());
                }
            })?;
        }
        HtmlPatchOp::RemoveEffect { element_id, effect_index } => {
            let n = s.find(element_id)?;
            edit_effect(&mut s, n, *effect_index, |effects, i| {
                effects.remove(i);
            })?;
        }
        HtmlPatchOp::SetBlendMode { element_id, blend_mode } => {
            let mode = parse_blend_mode(blend_mode).ok_or_else(|| invalid(format!("unknown blend mode `{blend_mode}`")))?;
            let n = s.find(element_id)?;
            let slug = blend_mode_slug(mode);
            s.set_attr(n, "data-blend-mode", (slug != "normal").then_some(slug.as_str()))?;
        }
        HtmlPatchOp::AddKeyframe { element_id, keyframe } => {
            let n = s.find(element_id)?;
            add_keyframe(&mut s, n, keyframe)?;
        }
        HtmlPatchOp::RemoveKeyframe { element_id, property, time } => {
            finite(Some(*time), "time")?;
            let n = s.find(element_id)?;
            remove_keyframe(&mut s, n, property, *time)?;
        }
        HtmlPatchOp::SetExpression { element_id, property, expression } => {
            let n = s.find(element_id)?;
            let slug = property.trim().to_ascii_lowercase().replace([' ', '_'], "-");
            if slug.is_empty() || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return Err(invalid(format!("invalid expression property `{property}`")));
            }
            s.set_attr(n, &format!("data-expr-{slug}"), expression.as_deref())?;
        }
        HtmlPatchOp::AddElement { html_snippet } => add_element(&mut s, html_snippet)?,
        HtmlPatchOp::DeleteElement { element_id } => {
            let n = s.find(element_id)?;
            let span = s.dom.nodes.get(n).and_then(|n| n.span).ok_or_else(|| not_found(element_id))?;
            let span = whole_lines(html, span);
            s.edits.push((span, String::new()));
        }
        HtmlPatchOp::SetVariable { name, value } => set_variable(&mut s, name, value)?,
        HtmlPatchOp::SetCompositionMeta { width, height, fps, duration } => {
            non_negative(*fps, "fps")?;
            non_negative(*duration, "duration")?;
            if *fps == Some(0.0) || *width == Some(0) || *height == Some(0) {
                return Err(invalid("composition dimensions and fps must be positive"));
            }
            set_meta(&mut s, *width, *height, *fps, *duration)?;
        }
    }
    Ok(s.finish())
}

fn set_timing(s: &mut Splices, n: NodeId, start: Option<f64>, duration: Option<f64>, track: Option<i32>) -> Res<()> {
    let attr = |name: &str| s.dom.attr(n, name).map(str::to_string);
    let number = |name: &str| attr(name).and_then(|v| v.trim().trim_end_matches('s').parse::<f64>().ok());
    let derived = number("data-end")
        .filter(|_| attr("data-duration").is_none())
        .map(|end| (end - number("data-start").unwrap_or(0.0)).max(0.0))
        .filter(|d| d.is_finite());
    let layer = attr("data-layer").filter(|_| attr("data-track-index").is_none());
    let trim = attr("data-playback-start").filter(|_| attr("data-media-start").is_none() && attr("data-trim-start").is_none());
    if let Some(v) = start {
        s.set_attr(n, "data-start", Some(&num(v)))?;
    }
    if let Some(v) = duration.or(derived) {
        s.set_attr(n, "data-duration", Some(&num(v)))?;
    }
    if let Some(v) = track.map(|t| t.to_string()).or(layer) {
        s.set_attr(n, "data-track-index", Some(&v))?;
    }
    if let Some(v) = trim {
        s.set_attr(n, "data-media-start", Some(&v))?;
    }
    for legacy in ["data-end", "data-layer", "data-playback-start"] {
        s.set_attr(n, legacy, None)?;
    }
    Ok(())
}

fn doc_element(html: &str, key: &str) -> Option<(CompositionDocument, usize)> {
    let doc = parse_html(html, None).ok()?;
    let i = doc.elements.iter().position(|e| e.id == key)?;
    Some((doc, i))
}

fn raw_px(e: &HfElement, name: &str) -> Option<f64> {
    e.style.css_raw.get(name)?.trim().trim_end_matches("px").parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Declarations moving / resizing the border box to `[x, y, width, height]` in stage px.
fn box_changes(s: &Splices, n: NodeId, target: [Option<f64>; 4]) -> Res<Vec<(String, Option<String>)>> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    if target.iter().all(Option::is_none) {
        return Ok(out);
    }
    let found = doc_element(s.html, &s.dom.element_key(n));
    let Some((doc, i)) = &found else {
        for (name, v) in ["left", "top", "width", "height"].iter().zip(target) {
            out.extend(v.map(|v| ((*name).to_string(), Some(px(v)))));
        }
        return Ok(out);
    };
    let Some(e) = doc.elements.get(*i) else { return Ok(out) };
    let raw = |name: &str| e.style.css_raw.get(name).map_or("", |v| v.trim());
    let position = match raw("position") {
        "" => "static",
        p => p,
    };
    let absolute = matches!(position, "absolute" | "fixed");
    // Origin of the containing block, needed when `left` / `top` are `auto`.
    let mut origin = (0.0, 0.0);
    let mut parent = e.parent.as_deref();
    for _ in 0..doc.elements.len() {
        let Some(p) = parent.and_then(|id| doc.elements.iter().find(|e| e.id == id)) else { break };
        if p.style.css_raw.get("position").is_some_and(|v| v != "static") {
            origin = (
                p.rect.x + raw_px(p, "border-left-width").unwrap_or(0.0),
                p.rect.y + raw_px(p, "border-top-width").unwrap_or(0.0),
            );
            break;
        }
        parent = p.parent.as_deref();
    }
    let mut moved = false;
    let axes = [("left", "right", target[0], e.rect.x, origin.0), ("top", "bottom", target[1], e.rect.y, origin.1)];
    for (near, far, want, current, origin) in axes {
        let Some(want) = want.filter(|w| (w - current).abs() > 1e-6) else { continue };
        let base = raw_px(e, near).unwrap_or(match (absolute, raw_px(e, far)) {
            (true, _) => current - origin,
            (false, Some(far)) if position != "static" => -far,
            _ => 0.0,
        });
        out.push((near.to_string(), Some(px(base + want - current))));
        if absolute && !matches!(raw(far), "" | "auto") {
            out.push((far.to_string(), Some("auto".to_string())));
        }
        moved = true;
    }
    if moved && position == "static" {
        out.insert(0, ("position".to_string(), Some("relative".to_string())));
    }
    let border_box = raw("box-sizing") == "border-box";
    let sizes = [("width", target[2], e.rect.width, "left", "right"), ("height", target[3], e.rect.height, "top", "bottom")];
    for (name, want, current, a, b) in sizes {
        let Some(want) = want.filter(|w| (w - current).abs() > 1e-6) else { continue };
        let extra: f64 = if border_box {
            0.0
        } else {
            [a, b]
                .iter()
                .flat_map(|side| [format!("padding-{side}"), format!("border-{side}-width")])
                .filter_map(|p| raw_px(e, &p))
                .sum()
        };
        out.push((name.to_string(), Some(px((want - extra).max(0.0)))));
    }
    Ok(out)
}

/// Splits `translate(..) rotate(..)` into `(lowercased name, source text)`.
fn transform_functions(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while let Some(open) = rest.find('(') {
        let mut depth = 0i32;
        let end = rest
            .char_indices()
            .skip_while(|(i, _)| *i < open)
            .find_map(|(i, c)| {
                depth += match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                (depth == 0).then_some(i + 1)
            })
            .unwrap_or(rest.len());
        out.push((rest[..open].trim().to_ascii_lowercase(), rest[..end].trim().to_string()));
        rest = &rest[end..];
    }
    out
}

fn scale_of(functions: &[(String, String)]) -> [f64; 2] {
    let mut scale = [1.0, 1.0];
    for (name, text) in functions {
        let args: Vec<f64> = text
            .split_once('(')
            .map_or("", |(_, a)| a.trim_end_matches(')'))
            .split(',')
            .filter_map(|v| match v.trim().strip_suffix('%') {
                Some(p) => p.parse::<f64>().ok().map(|p| p / 100.0),
                None => v.trim().parse().ok(),
            })
            .collect();
        let Some(&first) = args.first() else { continue };
        match name.as_str() {
            "scale" | "scale3d" => scale = [scale[0] * first, scale[1] * args.get(1).copied().unwrap_or(first)],
            "scalex" => scale[0] *= first,
            "scaley" => scale[1] *= first,
            _ => {}
        }
    }
    scale
}

fn transform_change(
    s: &Splices,
    n: NodeId,
    rotation: Option<f64>,
    scale_x: Option<f64>,
    scale_y: Option<f64>,
) -> Res<Option<(String, Option<String>)>> {
    if rotation.is_none() && scale_x.is_none() && scale_y.is_none() {
        return Ok(None);
    }
    let inline = parse_declarations(s.dom.attr(n, "style").unwrap_or(""));
    // An inline list overrides the stylesheet's, so start from the computed value.
    let current = winning(&inline, "transform").map(|d| d.value.clone()).or_else(|| {
        let (doc, i) = doc_element(s.html, &s.dom.element_key(n))?;
        doc.elements.get(i)?.style.css_raw.get("transform").cloned()
    });
    let mut functions = transform_functions(current.as_deref().unwrap_or(""));
    let is_scale = |n: &str| matches!(n, "scale" | "scalex" | "scaley" | "scale3d");
    let is_rotate = |n: &str| matches!(n, "rotate" | "rotatez");
    if let Some(deg) = rotation {
        let at = functions.iter().position(|(n, _)| is_rotate(n));
        let at = at.or_else(|| functions.iter().position(|(n, _)| is_scale(n))).unwrap_or(functions.len());
        functions.retain(|(n, _)| !is_rotate(n));
        functions.insert(at.min(functions.len()), ("rotate".into(), format!("rotate({}deg)", num(deg))));
    }
    if scale_x.is_some() || scale_y.is_some() {
        let old = scale_of(&functions);
        let (x, y) = (scale_x.unwrap_or(old[0]), scale_y.unwrap_or(old[1]));
        let at = functions.iter().position(|(n, _)| is_scale(n)).unwrap_or(functions.len());
        functions.retain(|(n, _)| !is_scale(n));
        let text = if num(x) == num(y) { format!("scale({})", num(x)) } else { format!("scale({}, {})", num(x), num(y)) };
        functions.insert(at.min(functions.len()), ("scale".into(), text));
    }
    let list: Vec<String> = functions.into_iter().map(|(_, t)| t).collect();
    Ok(Some(("transform".to_string(), Some(list.join(" ")))))
}

fn set_text(s: &mut Splices, n: NodeId, text: &str) -> Res<()> {
    let e = s.el(n)?;
    if matches!(e.tag.as_str(), "script" | "style") {
        return Err(invalid(format!("<{}> has no text content", e.tag)));
    }
    let own_text = s.dom.children(n).iter().find_map(|&c| {
        let node = s.dom.nodes.get(c)?;
        let NodeKind::Text(t) = &node.kind else { return None };
        node.span.filter(|_| !t.trim().is_empty())
    });
    if !s.dom.child_elements(n).is_empty()
        && let Some((a, b)) = own_text
    {
        let raw = s.src((a, b));
        let lead = leading_ws(raw);
        s.replace((a + lead, b - trailing_ws(raw).len()), escape_text(text));
        return Ok(());
    }
    let inner = match (e.self_closing, e.start_tag, e.end_tag, s.dom.nodes.get(n).and_then(|n| n.span)) {
        (_, Some(st), Some(et), _) => (st.1, et.0),
        (false, Some(st), None, Some(sp)) if sp.1 > st.1 => (st.1, sp.1),
        _ => return Err(invalid(format!("<{}> cannot hold text", e.tag))),
    };
    s.replace(inner, escape_text(text));
    Ok(())
}

fn style_change(property: &str, value: &str) -> Res<(String, Option<String>)> {
    let name = property.trim();
    let name = if name.starts_with("--") { name.to_string() } else { kebab(name) };
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) {
        return Err(invalid(format!("invalid CSS property `{property}`")));
    }
    let value = value.trim();
    if value.is_empty() {
        return Ok((name, None));
    }
    // Rejects values that would leak into further declarations.
    let probe = parse_declarations(&format!("{name}:{value};--hf-probe:1"));
    if probe.len() != 2 || probe.first().is_none_or(|d| d.name != name) {
        return Err(invalid(format!("invalid CSS value `{value}`")));
    }
    Ok((name, Some(value.to_string())))
}

fn kebab(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn data_effects(s: &Splices, n: NodeId) -> Res<Vec<HfEffectSpec>> {
    match s.dom.attr(n, "data-effect").filter(|v| !v.trim().is_empty()) {
        Some(v) => parse_effect_json(v).map(|(e, _)| e).map_err(invalid),
        None => Ok(Vec::new()),
    }
}

/// Runs `edit` on effect `index`, folding `data-fx` into `data-effect` when the target lives there.
fn edit_effect(s: &mut Splices, n: NodeId, index: usize, edit: impl FnOnce(&mut Vec<HfEffectSpec>, usize)) -> Res<()> {
    let shorthand = s.dom.attr(n, "data-fx").map(|v| parse_fx_shorthand(v).0).unwrap_or_default();
    let mut effects = data_effects(s, n)?;
    let count = shorthand.len();
    if index >= count + effects.len() {
        return Err(BridgeError::new("effect-index", format!("effect {index} out of range ({})", count + effects.len())));
    }
    let mut local = index.wrapping_sub(count);
    if index < count {
        effects.splice(0..0, shorthand);
        local = index;
        s.set_attr(n, "data-fx", None)?;
    }
    edit(&mut effects, local);
    let json = effects_to_json(&effects);
    s.set_attr_quoted(n, "data-effect", (!effects.is_empty()).then_some(json.as_str()), '\'')
}

fn data_keyframes(s: &Splices, n: NodeId) -> Res<Vec<HfKeyframeSpec>> {
    match s.dom.attr(n, "data-keyframes").filter(|v| !v.trim().is_empty()) {
        Some(v) => serde_json::from_str(v).map_err(|e| invalid(format!("data-keyframes: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// Tracks the element gets from scripts / CSS, i.e. with its `data-keyframes` ignored.
fn authored_tracks(s: &Splices, n: NodeId) -> Vec<HfKeyframeSpec> {
    let key = s.dom.element_key(n);
    let mut bare = Splices::new(s.html);
    if bare.set_attr(n, "data-keyframes", None).is_err() {
        return Vec::new();
    }
    let html = bare.finish();
    let Some((mut doc, i)) = doc_element(&html, &key) else { return Vec::new() };
    if i < doc.elements.len() { doc.elements.swap_remove(i).keyframes } else { Vec::new() }
}

/// JSON with integral numbers written without a fraction.
fn json_number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 { json!(v as i64) } else { json!(v) }
}

fn keyframes_json(keys: &[HfKeyframeSpec]) -> String {
    let items = keys.iter().map(|k| {
        let mut o = Map::new();
        o.insert("property".into(), json!(k.property));
        o.insert("time".into(), json_number(k.time));
        o.insert("value".into(), k.value.as_f64().map_or_else(|| k.value.clone(), json_number));
        if !k.easing.is_empty() {
            o.insert("easing".into(), json!(k.easing));
        }
        Value::Object(o)
    });
    Value::Array(items.collect()).to_string()
}

fn write_keyframes(s: &mut Splices, n: NodeId, mut keys: Vec<HfKeyframeSpec>) -> Res<()> {
    keys.sort_by(|a, b| a.property.cmp(&b.property).then(a.time.partial_cmp(&b.time).unwrap_or(Ordering::Equal)));
    let json = keyframes_json(&keys);
    s.set_attr_quoted(n, "data-keyframes", (!keys.is_empty()).then_some(json.as_str()), '\'')
}

fn add_keyframe(s: &mut Splices, n: NodeId, key: &HfKeyframeSpec) -> Res<()> {
    non_negative(Some(key.time), "time")?;
    let names = canonical_property(&key.property);
    if key.property.trim().is_empty() || key.value.is_null() {
        return Err(invalid("keyframe needs a property and a value"));
    }
    let mut keys = data_keyframes(s, n)?;
    let mut authored = None;
    for (i, name) in names.iter().enumerate() {
        if !keys.iter().any(|k| k.property == *name) {
            let tracks = authored.get_or_insert_with(|| authored_tracks(s, n));
            keys.extend(tracks.iter().filter(|k| k.property == *name).cloned());
        }
        let value = match &key.value {
            Value::Array(a) => a.get(i).cloned().ok_or_else(|| invalid("keyframe value has too few components"))?,
            v => v.clone(),
        };
        keys.retain(|k| k.property != *name || (k.time - key.time).abs() > KEY_EPS);
        keys.push(HfKeyframeSpec { property: name.clone(), time: key.time, value, easing: key.easing.clone() });
    }
    write_keyframes(s, n, keys)
}

fn remove_keyframe(s: &mut Splices, n: NodeId, property: &str, time: f64) -> Res<()> {
    let mut keys = data_keyframes(s, n)?;
    let authored = authored_tracks(s, n);
    let mut removed = false;
    for name in canonical_property(property) {
        if !keys.iter().any(|k| k.property == name) {
            keys.extend(authored.iter().filter(|k| k.property == name).cloned());
        }
        let count = keys.iter().filter(|k| k.property == name).count();
        let hit = |k: &HfKeyframeSpec| k.property == name && (k.time - time).abs() <= KEY_EPS;
        if !keys.iter().any(hit) {
            continue;
        }
        removed = true;
        // Dropping the only key would bring the scripted track back; one key is a static override.
        if count > 1 || !authored.iter().any(|k| k.property == name) {
            keys.retain(|k| !hit(k));
        }
    }
    if !removed {
        return Err(BridgeError::new("keyframe-not-found", format!("no `{property}` keyframe at {}s", num(time))));
    }
    write_keyframes(s, n, keys)
}

/// Extends a span over its indentation and line break when nothing else shares its lines.
fn whole_lines(html: &str, (a, b): Span) -> Span {
    let line = html.get(..a).and_then(|h| h.rfind('\n')).map_or(0, |i| i + 1);
    let rest = html.get(b..).unwrap_or("");
    let end = rest.find('\n').map_or(rest.len(), |i| i + 1);
    let alone = html.get(line..a).is_some_and(|h| h.trim().is_empty()) && rest.get(..end).is_some_and(|r| r.trim().is_empty());
    if alone { (line, b + end) } else { (a, b) }
}

fn add_element(s: &mut Splices, snippet: &str) -> Res<()> {
    let snippet = snippet.trim();
    let parsed = Dom::parse(snippet);
    if !parsed.descendants(0).into_iter().any(|n| parsed.element(n).is_some_and(|e| e.start_tag.is_some())) {
        return Err(invalid("snippet contains no element"));
    }
    let root = s.root()?;
    let e = s.el(root)?;
    let end = e.end_tag.map(|t| t.0).or_else(|| s.dom.nodes.get(root)?.span.map(|sp| sp.1));
    let end = end.ok_or_else(|| not_found("root"))?;
    let indent_of = |at: usize| {
        let line = s.src((0, at)).rfind('\n').map_or(0, |i| i + 1);
        Some(s.src((line, at))).filter(|w| w.trim().is_empty() && line > 0).map(|w| (line, w.to_string()))
    };
    let sibling = s
        .dom
        .child_elements(root)
        .into_iter()
        .filter_map(|c| s.dom.element(c)?.start_tag)
        .find_map(|t| indent_of(t.0))
        .map(|(_, w)| w);
    let newline = if s.html.contains("\r\n") { "\r\n" } else { "\n" };
    match indent_of(end) {
        Some((line, own)) => {
            let indent = sibling.unwrap_or_else(|| format!("{own}  "));
            s.edits.push(((line, line), format!("{indent}{snippet}{newline}")));
        }
        None => s.edits.push(((end, end), snippet.to_string())),
    }
    Ok(())
}

/// Converts `value` to the JSON type already stored.
fn retype(old: Option<&Value>, value: &str) -> Value {
    match old {
        Some(Value::Number(_)) => value.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(json_number),
        Some(Value::Bool(_)) => value.trim().parse::<bool>().ok().map(Value::Bool),
        _ => None,
    }
    .unwrap_or_else(|| json!(value))
}

fn set_variable(s: &mut Splices, name: &str, value: &str) -> Res<()> {
    let bare = name.trim().trim_start_matches("--");
    if bare.is_empty() {
        return Err(invalid("variable name is empty"));
    }
    let root = s.root()?;
    let mut declared = None;
    for n in s.dom.descendants(0) {
        if s.dom.tag(n) != "html" && n != root {
            continue;
        }
        if let Some(Ok(Value::Array(mut entries))) = s.dom.attr(n, "data-composition-variables").map(serde_json::from_str)
            && let Some(o) = entries
                .iter_mut()
                .filter_map(Value::as_object_mut)
                .find(|o| o.get("id").and_then(Value::as_str).is_some_and(|id| id.trim_start_matches("--") == bare))
        {
            let new = retype(o.get("default"), value);
            o.insert("default".into(), new);
            declared = Some((n, "data-composition-variables", Value::Array(entries).to_string()));
        }
    }
    // Explicit values override declared defaults.
    if let Some(Ok(Value::Object(mut values))) = s.dom.attr(root, "data-variable-values").map(serde_json::from_str)
        && let Some(slot) = values.iter_mut().find(|(k, _)| k.trim_start_matches("--") == bare).map(|(_, v)| v)
    {
        *slot = retype(Some(slot), value);
        declared = Some((root, "data-variable-values", Value::Object(values).to_string()));
    }
    if let Some((n, attr, json)) = declared {
        return s.set_attr_quoted(n, attr, Some(&json), '\'');
    }
    let property = format!("--{bare}");
    let (_, css) = style_change(&property, value)?;
    let css = css.ok_or_else(|| invalid("variable value is empty"))?;
    if css.contains("</") {
        return Err(invalid("variable value contains markup"));
    }
    let mut hit = None;
    for (offset, text) in s.style_blocks() {
        for rule in parse_stylesheet(text, (1920.0, 1080.0)).rules {
            let global = rule.selectors.selectors.iter().any(|q| matches!(q.text.trim(), ":root" | "html"));
            if let Some(d) = winning(&rule.decls, &property).filter(|_| global) {
                hit = Some((offset + d.value_span.0, offset + d.value_span.1));
            }
        }
    }
    match hit {
        Some(span) => {
            s.replace(span, css);
            Ok(())
        }
        None => s.set_style(root, &[(property, Some(css))]),
    }
}

fn is_px(v: &str) -> bool {
    v.trim().strip_suffix("px").is_some_and(|n| n.trim().parse::<f64>().is_ok())
}

fn set_meta(s: &mut Splices, width: Option<u32>, height: Option<u32>, fps: Option<f64>, duration: Option<f64>) -> Res<()> {
    let root = s.root()?;
    let sizes = [("width", width), ("height", height)];
    let inline = parse_declarations(s.dom.attr(root, "style").unwrap_or(""));
    let mut style = Vec::new();
    let mut css = Vec::new();
    for (name, v) in sizes.iter().filter_map(|(n, v)| Some((*n, f64::from((*v)?)))) {
        if winning(&inline, name).is_some_and(|d| is_px(&d.value)) {
            style.push((name.to_string(), Some(px(v))));
        }
        let old = s.dom.attr(root, &format!("data-{name}")).and_then(|v| v.trim().parse::<f64>().ok());
        for (offset, text) in s.style_blocks() {
            for rule in parse_stylesheet(text, (1920.0, 1080.0)).rules {
                let Some(d) = winning(&rule.decls, name).filter(|d| is_px(&d.value)) else { continue };
                let page = rule.selectors.selectors.iter().any(|q| matches!(q.text.trim(), "html" | "body"))
                    && old.is_some_and(|o| px(o) == d.value.trim());
                if page || rule.selectors.matches(&s.dom, root) {
                    css.push(((offset + d.value_span.0, offset + d.value_span.1), px(v)));
                }
            }
        }
        s.set_attr(root, &format!("data-{name}"), Some(&num(v)))?;
    }
    if let Some(v) = fps {
        s.set_attr(root, "data-fps", Some(&num(v)))?;
    }
    if let Some(v) = duration {
        s.set_attr(root, "data-duration", Some(&num(v)))?;
    }
    s.set_style(root, &style)?;
    for (span, text) in css {
        s.replace(span, text);
    }
    Ok(())
}

/// Writes a project back to HTML: a surgical merge into `existing`, else a canonical document.
pub fn emit_html(project: &Project, existing: Option<&str>) -> Result<String, BridgeError> {
    match existing {
        Some(html) => merge_project(project, html),
        None => emit_document(project),
    }
}

fn vec3(p: &Property) -> [f64; 3] {
    let v = p.keyframes.first().map_or(&p.value, |k| &k.value);
    v.as_vec3().or_else(|| v.as_vec2().map(|[x, y]| [x, y, 0.0])).unwrap_or_default()
}

fn scalar(p: &Property) -> f64 {
    p.keyframes.first().map_or(&p.value, |k| &k.value).as_f64().unwrap_or(0.0)
}

fn differs(a: f64, b: f64) -> bool {
    (a - b).abs() > 1e-6
}

/// Element id owning a layer named `id` or `id/...`; the longest match wins.
fn layer_element<'d>(doc: &'d CompositionDocument, layer: &str) -> Option<&'d HfElement> {
    doc.elements
        .iter()
        .filter(|e| layer.strip_prefix(e.id.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('/')))
        .max_by_key(|e| e.id.len())
}

fn merge_project(project: &Project, html: &str) -> Res<String> {
    let (doc, base) = compile_html_to_project(html, None)?;
    let mut out = html.to_string();
    let mut done: Vec<(&str, &str)> = Vec::new();
    for old_comp in base.comps() {
        let Some(new_comp) = project.comp_by_name(&old_comp.name) else { continue };
        for old in &old_comp.layers {
            let Some(new) = new_comp.layer_by_name(&old.name) else { continue };
            let Some(e) = layer_element(&doc, &old.name).filter(|_| old != new) else { continue };
            for (kind, op) in layer_ops(e, old, new, html) {
                // Several layers may paint one element; the first change of each kind wins.
                if !done.contains(&(e.id.as_str(), kind)) {
                    done.push((e.id.as_str(), kind));
                    out = apply_patch(&out, &op)?;
                }
            }
            if let Some(effects) = changed_effects(e, old, new).filter(|_| !done.contains(&(e.id.as_str(), "effects"))) {
                done.push((e.id.as_str(), "effects"));
                let mut s = Splices::new(&out);
                let n = s.find(&e.id)?;
                let json = effects_to_json(&effects);
                s.set_attr(n, "data-fx", None)?;
                s.set_attr_quoted(n, "data-effect", (!effects.is_empty()).then_some(json.as_str()), '\'')?;
                out = s.finish();
            }
        }
    }
    Ok(out)
}

fn layer_ops(e: &HfElement, old: &Layer, new: &Layer, html: &str) -> Vec<(&'static str, HtmlPatchOp)> {
    let element_id = e.id.clone();
    let mut ops = Vec::new();
    let (start, end) = (new.in_point - old.in_point, new.out_point - old.out_point);
    if differs(start, 0.0) || differs(end, 0.0) {
        // `data-start` is relative to the parent composition, so shift the authored number.
        let dom = Dom::parse(html);
        let authored = dom.find_by_key(&e.id).and_then(|n| dom.attr(n, "data-start")?.trim().parse::<f64>().ok());
        ops.push((
            "timing",
            HtmlPatchOp::SetTiming {
                element_id: element_id.clone(),
                start: differs(start, 0.0).then(|| authored.unwrap_or(e.start) + start),
                duration: differs(end, start).then(|| (e.duration + end - start).max(0.0)),
                track_index: None,
            },
        ));
    }
    if old.blend_mode != new.blend_mode {
        let blend_mode = blend_mode_slug(new.blend_mode);
        ops.push(("blend", HtmlPatchOp::SetBlendMode { element_id: element_id.clone(), blend_mode }));
    }
    let (po, pn) = (vec3(&old.transform.position), vec3(&new.transform.position));
    let (dx, dy) = (pn[0] - po[0], pn[1] - po[1]);
    let (oo, on) = (scalar(&old.transform.opacity), scalar(&new.transform.opacity));
    if differs(dx, 0.0) || differs(dy, 0.0) || differs(oo, on) {
        ops.push((
            "transform",
            HtmlPatchOp::SetTransform {
                element_id: element_id.clone(),
                x: differs(dx, 0.0).then_some(e.rect.x + dx),
                y: differs(dy, 0.0).then_some(e.rect.y + dy),
                width: None,
                height: None,
                rotation: None,
                scale_x: None,
                scale_y: None,
                opacity: differs(oo, on).then_some((on / 100.0).clamp(0.0, 1.0)),
            },
        ));
    }
    if let (Some(a), Some(b)) = (&old.text, &new.text) {
        let (a, b) = (a.text_at(new.in_point), b.text_at(new.in_point));
        if a != b {
            ops.push(("text", HtmlPatchOp::SetText { element_id: element_id.clone(), text: b }));
        }
    }
    for ((name, a), (_, b)) in transform_properties(old).into_iter().zip(transform_properties(new)) {
        let code = |p: &Property| p.expression.clone().filter(|_| p.expression_enabled);
        if code(a) != code(b) {
            let op = HtmlPatchOp::SetExpression { element_id: element_id.clone(), property: name.into(), expression: code(b) };
            ops.push((name, op));
        }
    }
    ops
}

fn transform_properties(l: &Layer) -> [(&'static str, &Property); 7] {
    let t = &l.transform;
    [
        ("position", &t.position),
        ("anchor-point", &t.anchor_point),
        ("scale", &t.scale),
        ("rotation", &t.z_rotation),
        ("rotation-x", &t.x_rotation),
        ("rotation-y", &t.y_rotation),
        ("opacity", &t.opacity),
    ]
}

/// Effects the compiler derived from CSS (filters) are matched by uid / id and left to the CSS.
fn changed_effects(e: &HfElement, old: &Layer, new: &Layer) -> Option<Vec<HfEffectSpec>> {
    let specs = |l: &Layer| l.effects.iter().map(effect_to_spec).collect::<Vec<_>>();
    let (before, mut after) = (specs(old), specs(new));
    if before == after {
        return None;
    }
    let count = e.vfx_effects.len();
    let window = |at: usize| {
        before.get(at..at + count).is_some_and(|w| w.iter().zip(&e.vfx_effects).all(|(a, b)| a.effect_id == b.effect_id))
    };
    let first = (0..=before.len()).rev().find(|&i| window(i)).unwrap_or(before.len());
    for (i, extra) in before.iter().enumerate() {
        if (i < first || i >= first + count) && let Some(at) = after.iter().position(|a| a.effect_id == extra.effect_id) {
            after.remove(at);
        }
    }
    Some(after)
}

const MAX_DEPTH: usize = 16;

/// Attributes in insertion order; empty values are skipped.
#[derive(Default)]
struct Tag {
    attrs: String,
    style: Vec<String>,
}

impl Tag {
    fn attr(&mut self, name: &str, value: &str) {
        self.attrs.push_str(&format!(" {name}=\"{}\"", escape_attr(value, '"')));
    }

    fn json(&mut self, name: &str, value: &str) {
        self.attrs.push_str(&format!(" {name}='{}'", escape_attr(value, '\'')));
    }

    fn css(&mut self, name: &str, value: impl AsRef<str>) {
        self.style.push(format!("{name}: {}", value.as_ref()));
    }
}

struct Emitter<'a> {
    project: &'a Project,
    ids: Vec<String>,
    out: String,
}

fn emit_document(project: &Project) -> Res<String> {
    let comp = project
        .active_comp()
        .or_else(|| project.comps().next())
        .ok_or_else(|| BridgeError::new("no-composition", "project has no composition"))?;
    let mut e = Emitter { project, ids: Vec::new(), out: String::new() };
    let id = e.unique(&comp.name);
    let (w, h) = (comp.width, comp.height);
    let background = format_color(comp.bg_color);
    e.out = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"UTF-8\">\n  <title>{}</title>\n  <style>\n    \
         html, body {{ margin: 0; padding: 0; }}\n    [data-composition-id] {{ position: relative; overflow: hidden; }}\n    \
         .clip {{ position: absolute; box-sizing: border-box; margin: 0; }}\n  </style>\n</head>\n<body>\n  \
         <div id=\"{id}\" data-composition-id=\"{id}\" data-start=\"0\" data-width=\"{w}\" data-height=\"{h}\" data-fps=\"{}\" \
         data-duration=\"{}\" style=\"width: {w}px; height: {h}px; background: {background}\">\n",
        escape_text(&comp.name),
        num(comp.frame_rate.as_f64()),
        num(comp.duration),
    );
    e.layers(comp, None, 0.0, 2, &mut vec![comp.id]);
    e.out.push_str("  </div>\n</body>\n</html>\n");
    Ok(e.out)
}

/// Layers that may contain their parented children in HTML.
fn nests(l: &Layer) -> bool {
    matches!(l.kind, LayerKind::Null | LayerKind::Solid | LayerKind::Precomp)
}

impl Emitter<'_> {
    fn unique(&mut self, name: &str) -> String {
        let mut base: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '-' })
            .collect();
        base = base.trim_matches('-').to_string();
        if !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
            base = format!("layer-{base}").trim_end_matches('-').to_string();
        }
        let mut id = base.clone();
        let mut n = 2;
        while self.ids.contains(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        self.ids.push(id.clone());
        id
    }

    /// Emits the children of `parent`, bottom of the stack first (engine index 0 is topmost).
    fn layers(&mut self, comp: &Comp, parent: Option<&Layer>, offset: f64, depth: usize, stack: &mut Vec<u64>) {
        if depth > MAX_DEPTH {
            return;
        }
        for (i, layer) in comp.layers.iter().enumerate().rev() {
            let owner = layer.parent_id.and_then(|id| comp.layer_by_id(id)).filter(|p| nests(p) && p.uid != layer.uid);
            if owner.map(|p| p.uid) == parent.map(|p| p.uid) {
                self.layer(comp, layer, comp.layers.len() - 1 - i, offset, depth, stack);
            }
        }
    }

    fn layer(&mut self, comp: &Comp, l: &Layer, track: usize, offset: f64, depth: usize, stack: &mut Vec<u64>) {
        let id = self.unique(&l.name);
        let indent = "  ".repeat(depth);
        let mut t = Tag::default();
        t.attr("id", &id);
        t.attr("data-start", &num(l.in_point));
        t.attr("data-duration", &num((l.out_point - l.in_point).max(0.0)));
        t.attr("data-track-index", &track.to_string());
        if matches!(l.kind, LayerKind::Camera | LayerKind::Light) {
            scene_attrs(l, &mut t);
            let tag = if l.kind == LayerKind::Camera { "rfx-camera" } else { "rfx-light" };
            self.out.push_str(&format!("{indent}<{tag}{}></{tag}>\n", t.attrs));
            return;
        }
        t.attr("class", "clip");
        let source = l.source_id.and_then(|id| self.project.item_by_id(id));
        let (cw, ch) = (f64::from(comp.width), f64::from(comp.height));
        let mut size = l.solid_size.map_or((cw, ch), |[w, h]| (f64::from(w), f64::from(h)));
        let mut origin = (0.0, 0.0);
        let mut tag = "div";
        let mut inner = String::new();
        let mut nested = None;
        match (l.kind, source) {
            (LayerKind::Text, _) => {
                if let Some(d) = &l.text {
                    (origin, size) = text_css(d, cw, &mut t);
                    inner = escape_text(&d.text_at(l.in_point));
                }
            }
            (LayerKind::Shape, _) => {
                tag = "svg";
                t.attr("viewBox", &format!("0 0 {} {}", num(cw), num(ch)));
                t.css("overflow", "visible");
                shape_markup(&l.shapes, &mut inner, 0);
            }
            (_, Some(ProjectItem::Solid(s))) => {
                size = (f64::from(s.width), f64::from(s.height));
                t.css("background", format_color(l.solid_color.unwrap_or(s.color)));
            }
            (_, Some(ProjectItem::Footage(f))) => {
                tag = match f.kind {
                    FootageKind::Video => "video",
                    FootageKind::Audio => "audio",
                    _ => "img",
                };
                t.attr("src", &f.active_path().to_string_lossy().replace('\\', "/"));
                if tag != "img" {
                    let trim = l.in_point - l.start_time;
                    if differs(trim, 0.0) {
                        t.attr("data-media-start", &num(trim));
                    }
                    if l.time_stretch > 0.0 && differs(l.time_stretch, 100.0) {
                        t.attr("data-playback-rate", &num(100.0 / l.time_stretch));
                    }
                }
                if f.width > 0 && f.height > 0 {
                    size = (f64::from(f.width), f64::from(f.height));
                }
            }
            (_, Some(ProjectItem::Comp(c))) => {
                size = (f64::from(c.width), f64::from(c.height));
                t.attr("data-composition-id", &id);
                t.attr("data-width", &c.width.to_string());
                t.attr("data-height", &c.height.to_string());
                t.css("overflow", "hidden");
                nested = Some(c);
            }
            (LayerKind::Null, _) => t.attr("data-null", "true"),
            _ if l.adjustment_layer => {}
            _ => {
                if let Some(c) = l.solid_color {
                    t.css("background", format_color(c));
                }
            }
        }
        if l.adjustment_layer {
            t.attr("data-adjustment", "true");
        }
        self.common(comp, l, origin, size, offset, &mut t);
        let style = t.style.join("; ");
        self.out.push_str(&format!("{indent}<{tag}{} style=\"{}\"", t.attrs, escape_attr(&style, '"')));
        if tag == "img" {
            self.out.push_str(">\n");
            return;
        }
        self.out.push('>');
        self.out.push_str(&inner);
        let mark = self.out.len();
        self.out.push('\n');
        let body = self.out.len();
        if let Some(c) = nested.filter(|c| !stack.contains(&c.id)) {
            stack.push(c.id);
            self.layers(c, None, offset + l.start_time, depth + 1, stack);
            stack.pop();
        }
        if nests(l) {
            self.layers(comp, Some(l), offset, depth + 1, stack);
        }
        if self.out.len() == body {
            self.out.truncate(mark);
        } else {
            self.out.push_str(&indent);
        }
        self.out.push_str(&format!("</{tag}>\n"));
    }

    fn common(&self, comp: &Comp, l: &Layer, origin: (f64, f64), size: (f64, f64), offset: f64, t: &mut Tag) {
        let tr = &l.transform;
        let axis = |i: usize, sep: &Option<Property>| sep.as_ref().map_or(vec3(&tr.position).get(i).copied().unwrap_or(0.0), scalar);
        let position = [axis(0, &tr.position_x), axis(1, &tr.position_y), axis(2, &tr.position_z)];
        let anchor = vec3(&tr.anchor_point);
        t.css("left", px(position[0] - anchor[0] + origin.0));
        t.css("top", px(position[1] - anchor[1] + origin.1));
        t.css("width", px(size.0));
        t.css("height", px(size.1));
        t.css("transform-origin", format!("{} {}", px(anchor[0] - origin.0), px(anchor[1] - origin.1)));
        let scale = vec3(&tr.scale);
        let mut transform = Vec::new();
        if l.is_3d {
            t.attr("data-3d", "true");
            for (name, v) in [("data-pos-z", position[2]), ("data-rot-x", scalar(&tr.x_rotation)), ("data-rot-y", scalar(&tr.y_rotation))] {
                if differs(v, 0.0) {
                    t.attr(name, &num(v));
                }
            }
        }
        if differs(scalar(&tr.z_rotation), 0.0) {
            transform.push(format!("rotate({}deg)", num(scalar(&tr.z_rotation))));
        }
        if differs(scale[0], 100.0) || differs(scale[1], 100.0) {
            transform.push(format!("scale({}, {})", num(scale[0] / 100.0), num(scale[1] / 100.0)));
        }
        if !transform.is_empty() {
            t.css("transform", transform.join(" "));
        }
        if differs(scalar(&tr.opacity), 100.0) {
            t.css("opacity", num(scalar(&tr.opacity) / 100.0));
        }
        if !l.enabled {
            t.css("visibility", "hidden");
        }
        if l.blend_mode != BlendMode::Normal {
            t.attr("data-blend-mode", &blend_mode_slug(l.blend_mode));
        }
        if !l.effects.is_empty() {
            let specs: Vec<HfEffectSpec> = l.effects.iter().map(effect_to_spec).collect();
            t.json("data-effect", &effects_to_json(&specs));
        }
        if !l.layer_styles.is_empty() {
            let styles: Vec<Value> = l.layer_styles.iter().map(layer_style_to_json).collect();
            t.json("data-layer-style", &Value::Array(styles).to_string());
        }
        mask_attrs(l, origin, t);
        if l.track_matte != TrackMatteType::None {
            let kind = match l.track_matte {
                TrackMatteType::AlphaInverted => "alpha-inverted",
                TrackMatteType::Luma => "luma",
                TrackMatteType::LumaInverted => "luma-inverted",
                _ => "alpha",
            };
            let index = comp.layers.iter().position(|o| o.uid == l.uid);
            let above = index.and_then(|i| comp.layers.get(i.checked_sub(1)?));
            match l.track_matte_layer_id.and_then(|id| comp.layer_by_id(id)).or(above) {
                Some(m) => t.attr("data-track-matte", &format!("{kind}:#{}", self.id_of(&m.name))),
                None => t.attr("data-track-matte", kind),
            }
        }
        let mut keys = Vec::new();
        let (sx, sy) = (position[0], position[1]);
        push_track(&mut keys, "x", &tr.position, 0, offset, &|v| v - sx);
        push_track(&mut keys, "y", &tr.position, 1, offset, &|v| v - sy);
        for (name, p, base) in [("x", &tr.position_x, sx), ("y", &tr.position_y, sy)] {
            if let Some(p) = p {
                keys.retain(|k: &HfKeyframeSpec| k.property != name);
                push_track(&mut keys, name, p, 0, offset, &|v| v - base);
            }
        }
        push_track(&mut keys, "scaleX", &tr.scale, 0, offset, &|v| v / 100.0);
        push_track(&mut keys, "scaleY", &tr.scale, 1, offset, &|v| v / 100.0);
        push_track(&mut keys, "rotation", &tr.z_rotation, 0, offset, &|v| v);
        push_track(&mut keys, "opacity", &tr.opacity, 0, offset, &|v| v / 100.0);
        if l.is_3d {
            push_track(&mut keys, "rotationX", &tr.x_rotation, 0, offset, &|v| -v);
            push_track(&mut keys, "rotationY", &tr.y_rotation, 0, offset, &|v| -v);
        }
        if !keys.is_empty() {
            t.json("data-keyframes", &keyframes_json(&keys));
        }
        for (name, p) in transform_properties(l) {
            if let Some(code) = p.expression.as_ref().filter(|_| p.expression_enabled) {
                t.attr(&format!("data-expr-{name}"), code);
            }
        }
    }

    /// Id a (possibly not yet emitted) layer gets when its name is unique.
    fn id_of(&self, name: &str) -> String {
        Emitter { project: self.project, ids: Vec::new(), out: String::new() }.unique(name)
    }
}

fn push_track(out: &mut Vec<HfKeyframeSpec>, name: &str, p: &Property, dim: usize, offset: f64, map: &dyn Fn(f64) -> f64) {
    let at = |v: &PropValue| v.to_components().get(dim).copied().unwrap_or(0.0);
    for (i, k) in p.keyframes.iter().enumerate() {
        let previous = i.checked_sub(1).and_then(|i| p.keyframes.get(i));
        let easing = previous.map_or_else(String::new, |a| {
            if a.out_interp == KeyInterp::Hold {
                return "hold".into();
            }
            if a.out_interp == KeyInterp::Linear && k.in_interp == KeyInterp::Linear {
                return "none".into();
            }
            let ease = |e: &[rattlefx_engine::model::KeyframeEase]| e.get(dim).or(e.first()).copied().unwrap_or_default();
            let (o, n) = (ease(&a.out_ease), ease(&k.in_ease));
            let (dt, dv) = (k.time - a.time, at(&k.value) - at(&a.value));
            let slope = |speed: f64| if dv.abs() > 1e-9 { speed * dt / dv } else { 0.0 };
            let (x1, x2) = (o.influence_fraction(), n.influence_fraction());
            let y1 = if a.out_interp == KeyInterp::Linear { x1 } else { slope(o.speed) * x1 };
            let y2 = if k.in_interp == KeyInterp::Linear { x2 } else { slope(n.speed) * x2 };
            format!("cubic-bezier({}, {}, {}, {})", num(x1), num(y1), num(1.0 - x2), num(1.0 - y2))
        });
        out.push(HfKeyframeSpec { property: name.into(), time: k.time + offset, value: json!(map(at(&k.value))), easing });
    }
}

fn mask_attrs(l: &Layer, origin: (f64, f64), t: &mut Tag) {
    let masks: Vec<_> = l.masks.iter().filter(|m| m.mode != MaskMode::None).collect();
    let Some(first) = masks.first() else { return };
    let paths: Vec<String> = masks
        .iter()
        .filter_map(|m| m.path.keyframes.first().map_or(&m.path.value, |k| &k.value).as_path())
        .map(|p| path_data(p, (-origin.0, -origin.1)))
        .collect();
    t.attr("data-mask", &paths.join(" "));
    let mode = match first.mode {
        _ if first.inverted => "subtract",
        MaskMode::Subtract => "subtract",
        MaskMode::Intersect => "intersect",
        MaskMode::Lighten => "lighten",
        MaskMode::Darken => "darken",
        MaskMode::Difference => "difference",
        _ => "add",
    };
    if mode != "add" {
        t.attr("data-mask-mode", mode);
    }
    let feather = first.feather.value.as_vec2().unwrap_or_default();
    if differs(feather[0], 0.0) || differs(feather[1], 0.0) {
        t.attr("data-mask-feather", &format!("{} {}", num(feather[0]), num(feather[1])));
    }
}

fn path_data(p: &BezierPath, (dx, dy): (f64, f64)) -> String {
    let point = |a: [f64; 2], b: [f64; 2]| format!("{} {}", num(a[0] + b[0] + dx), num(a[1] + b[1] + dy));
    let Some(first) = p.vertices.first() else { return String::new() };
    let mut d = format!("M {}", point(first.pos, [0.0; 2]));
    let closing = p.closed.then_some(first);
    for (a, b) in p.vertices.iter().zip(p.vertices.iter().skip(1).chain(closing)) {
        if a.out_tangent == [0.0; 2] && b.in_tangent == [0.0; 2] {
            d.push_str(&format!(" L {}", point(b.pos, [0.0; 2])));
        } else {
            let (c1, c2) = (point(a.pos, a.out_tangent), point(b.pos, b.in_tangent));
            d.push_str(&format!(" C {c1} {c2} {}", point(b.pos, [0.0; 2])));
        }
    }
    if p.closed {
        d.push_str(" Z");
    }
    d
}

/// Emits font CSS; returns the box origin in layer space and the box size.
fn text_css(d: &TextDocument, comp_w: f64, t: &mut Tag) -> ((f64, f64), (f64, f64)) {
    let line = d.leading.filter(|l| *l > 0.0).unwrap_or(d.font_size * 1.2);
    let style = d.font_style.to_ascii_lowercase();
    let weight = [("thin", 100), ("extralight", 200), ("light", 300), ("medium", 500), ("semibold", 600), ("extrabold", 800)]
        .into_iter()
        .chain([("black", 900), ("bold", 700)])
        .find(|(n, _)| style.replace([' ', '-'], "").contains(n))
        .map_or(if d.faux_bold { 700 } else { 400 }, |(_, w)| w);
    let align = match d.align {
        TextAlign::Center | TextAlign::JustifyCenter => "center",
        TextAlign::Right | TextAlign::JustifyRight => "right",
        TextAlign::JustifyLeft | TextAlign::JustifyAll => "justify",
        TextAlign::Left => "left",
    };
    t.css("font-family", format!("'{}'", d.font_family.replace(['\'', '\\'], "")));
    t.css("font-size", px(d.font_size));
    t.css("font-weight", weight.to_string());
    if d.faux_italic || style.contains("italic") || style.contains("oblique") {
        t.css("font-style", "italic");
    }
    t.css("line-height", px(line));
    t.css("text-align", align);
    t.css("color", if d.apply_fill { format_color(d.fill_color) } else { "transparent".into() });
    if d.tracking != 0.0 {
        // Tracking is in 1/1000 em.
        t.css("letter-spacing", px(d.tracking * d.font_size / 1000.0));
    }
    if d.apply_stroke {
        t.css("-webkit-text-stroke", format!("{} {}", px(d.stroke_width), format_color(d.stroke_color)));
    }
    if d.all_caps {
        t.css("text-transform", "uppercase");
    }
    if let Some([w, h]) = d.box_size {
        t.css("white-space", "pre-wrap");
        return ((0.0, 0.0), (w, h));
    }
    t.css("white-space", "pre");
    let left = match align {
        "center" => -comp_w / 2.0,
        "right" => -comp_w,
        _ => 0.0,
    };
    // Point text sits on its first baseline: about 0.35 em below the middle of the line box.
    let lines = d.text.split(['\n', '\r']).count().max(1) as f64;
    ((left, -(line / 2.0 + 0.35 * d.font_size)), (comp_w, line * lines))
}

fn scene_attrs(l: &Layer, t: &mut Tag) {
    let list = |p: &Property| vec3(p).map(num).join(" ");
    t.attr("position", &list(&l.transform.position));
    if let Some(c) = &l.camera {
        t.attr("target", &list(&c.point_of_interest));
        t.attr("zoom", &num(scalar(&c.zoom)));
        if c.depth_of_field.value.as_bool() == Some(true) {
            t.attr("dof", "true");
            for (name, p) in [("focus-distance", &c.focus_distance), ("aperture", &c.aperture), ("blur-level", &c.blur_level)] {
                t.attr(name, &num(scalar(p)));
            }
        }
    }
    if let Some(o) = &l.light {
        let kind = match o.kind {
            LightKind::Parallel => "parallel",
            LightKind::Spot => "spot",
            LightKind::Point => "point",
            LightKind::Ambient => "ambient",
        };
        t.attr("type", kind);
        t.attr("target", &list(&o.point_of_interest));
        t.attr("color", &format_color(o.color.value.as_color().unwrap_or([1.0; 4])));
        t.attr("intensity", &num(scalar(&o.intensity)));
        if o.kind == LightKind::Spot {
            t.attr("cone-angle", &num(scalar(&o.cone_angle)));
            t.attr("cone-feather", &num(scalar(&o.cone_feather)));
        }
        if o.casts_shadows.value.as_bool() == Some(true) {
            t.attr("casts-shadows", "true");
            t.attr("shadow-darkness", &num(scalar(&o.shadow_darkness)));
            t.attr("shadow-diffusion", &num(scalar(&o.shadow_diffusion)));
        }
    }
}

fn vec2(p: &Property) -> [f64; 2] {
    let v = vec3(p);
    [v[0], v[1]]
}

fn shape_transform(t: &ShapeTransform) -> String {
    let (a, p, s) = (vec2(&t.anchor_point), vec2(&t.position), vec2(&t.scale));
    let mut out = Vec::new();
    if p != [0.0; 2] {
        out.push(format!("translate({} {})", num(p[0]), num(p[1])));
    }
    if scalar(&t.rotation) != 0.0 {
        out.push(format!("rotate({})", num(scalar(&t.rotation))));
    }
    if s != [100.0; 2] {
        out.push(format!("scale({} {})", num(s[0] / 100.0), num(s[1] / 100.0)));
    }
    if a != [0.0; 2] {
        out.push(format!("translate({} {})", num(-a[0]), num(-a[1])));
    }
    out.join(" ")
}

/// Fill / stroke presentation attributes of the paints in one group (the topmost of each wins).
fn paint_attrs(items: &[ShapeItem]) -> String {
    let (mut fill, mut stroke) = (None, None);
    for item in items {
        match item {
            ShapeItem::Fill { enabled: true, color, opacity, fill_rule, .. } if fill.is_none() => {
                let mut t = Tag::default();
                t.attr("fill", &format_color(color.value.as_color().unwrap_or([0.0, 0.0, 0.0, 1.0])));
                if differs(scalar(opacity), 100.0) {
                    t.attr("fill-opacity", &num(scalar(opacity) / 100.0));
                }
                if *fill_rule != FillRule::NonZero {
                    t.attr("fill-rule", "evenodd");
                }
                fill = Some(t.attrs);
            }
            ShapeItem::Stroke { enabled: true, color, opacity, width, line_cap, line_join, dashes, dash_offset, .. }
                if stroke.is_none() =>
            {
                let mut t = Tag::default();
                t.attr("stroke", &format_color(color.value.as_color().unwrap_or([0.0, 0.0, 0.0, 1.0])));
                t.attr("stroke-width", &num(scalar(width)));
                if differs(scalar(opacity), 100.0) {
                    t.attr("stroke-opacity", &num(scalar(opacity) / 100.0));
                }
                match line_cap {
                    LineCap::Butt => {}
                    LineCap::Round => t.attr("stroke-linecap", "round"),
                    LineCap::Projecting => t.attr("stroke-linecap", "square"),
                }
                match line_join {
                    LineJoin::Miter => {}
                    LineJoin::Round => t.attr("stroke-linejoin", "round"),
                    LineJoin::Bevel => t.attr("stroke-linejoin", "bevel"),
                }
                if !dashes.is_empty() {
                    t.attr("stroke-dasharray", &dashes.iter().map(|d| num(scalar(d))).collect::<Vec<_>>().join(" "));
                    t.attr("stroke-dashoffset", &num(scalar(dash_offset)));
                }
                stroke = Some(t.attrs);
            }
            _ => {}
        }
    }
    format!("{}{}", fill.unwrap_or_else(|| " fill=\"none\"".into()), stroke.unwrap_or_default())
}

fn shape_markup(items: &[ShapeItem], out: &mut String, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let paint = paint_attrs(items);
    // Engine item 0 is topmost; SVG paints later siblings on top.
    for item in items.iter().rev() {
        let mut t = Tag::default();
        let tag = match item {
            ShapeItem::Group { enabled: true, items, transform, .. } => {
                let matrix = shape_transform(transform);
                if !matrix.is_empty() {
                    t.attr("transform", &matrix);
                }
                if differs(scalar(&transform.opacity), 100.0) {
                    t.attr("opacity", &num(scalar(&transform.opacity) / 100.0));
                }
                out.push_str(&format!("<g{}>", t.attrs));
                shape_markup(items, out, depth + 1);
                out.push_str("</g>");
                continue;
            }
            ShapeItem::Rect { enabled: true, size, position, roundness, .. } => {
                let (s, p) = (vec2(size), vec2(position));
                for (name, v) in [("x", p[0] - s[0] / 2.0), ("y", p[1] - s[1] / 2.0), ("width", s[0]), ("height", s[1])] {
                    t.attr(name, &num(v));
                }
                if scalar(roundness) > 0.0 {
                    t.attr("rx", &num(scalar(roundness)));
                }
                "rect"
            }
            ShapeItem::Ellipse { enabled: true, size, position, .. } => {
                let (s, p) = (vec2(size), vec2(position));
                for (name, v) in [("cx", p[0]), ("cy", p[1]), ("rx", s[0] / 2.0), ("ry", s[1] / 2.0)] {
                    t.attr(name, &num(v));
                }
                "ellipse"
            }
            ShapeItem::Path { enabled: true, path, .. } => {
                let value = path.keyframes.first().map_or(&path.value, |k| &k.value);
                let Some(p) = value.as_path() else { continue };
                t.attr("d", &path_data(p, (0.0, 0.0)));
                "path"
            }
            _ => continue,
        };
        out.push_str(&format!("<{tag}{}{paint}/>", t.attrs));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "<!-- <div id=\"a\"> -->\r\n<HTML><head><style>:root { --brand: #f00; /* x */ }\r\n#stage{width:1920px;height:1080px}</style></head><BODY>\r\n<div id=\"stage\" data-composition-id=\"main\" data-width=1920 data-height=1080>\r\n    <DIV id='a' class=clip data-start=\"1\" data-end='4'\r\n         data-layer=2 style='color:red; background:url(\"a;b.png\") ;top:3px'>Fish &amp; chips</DIV>\r\n    <p id=b title=\"&copy; x\">Hi <b>there</b></p>\r\n    <img id=c src=x.png/>\r\n</div>\r\n<script>var s = '<div id=\"a\">';</script></BODY></HTML>\r\n";

    fn run(op: Value) -> Res<String> {
        apply_patch(DOC, &serde_json::from_value(op).unwrap())
    }

    /// The edit must equal one textual replacement in the document.
    fn check(op: Value, from: &str, to: &str) {
        assert_eq!(DOC.matches(from).count(), 1, "{from}");
        let out = run(op.clone()).unwrap();
        assert_eq!(out, DOC.replacen(from, to, 1));
    }

    #[test]
    fn edits_are_byte_exact() {
        check(
            json!({"op":"set_timing","element_id":"a","start":1.5}),
            "data-start=\"1\" data-end='4'\r\n         data-layer=2 style='color:red; background:url(\"a;b.png\") ;top:3px'",
            "data-start=\"1.5\" style='color:red; background:url(\"a;b.png\") ;top:3px' data-duration=\"3\" data-track-index=\"2\"",
        );
        check(json!({"op":"set_style","element_id":"a","property":"color","value":"blue"}), "color:red", "color:blue");
        check(json!({"op":"set_style","element_id":"a","property":"color","value":""}), "color:red; ", "");
        check(json!({"op":"set_style","element_id":"a","property":"zIndex","value":"3"}), "top:3px", "top:3px; z-index: 3");
        check(json!({"op":"set_text","element_id":"a","text":"a < b"}), "Fish &amp; chips", "a &lt; b");
        check(json!({"op":"set_text","element_id":"b","text":"Yo"}), "Hi <b>", "Yo <b>");
        check(json!({"op":"delete_element","element_id":"c"}), "    <img id=c src=x.png/>\r\n", "");
        check(json!({"op":"set_blend_mode","element_id":"b","blend_mode":"Screen"}), "&copy; x\"", "&copy; x\" data-blend-mode=\"screen\"");
        check(json!({"op":"set_variable","name":"brand","value":"#0f0"}), "#f00", "#0f0");
        check(json!({"op":"add_element","html_snippet":"<i>n</i>"}), "</div>\r\n<script>", "    <i>n</i>\r\n</div>\r\n<script>");
    }

    #[test]
    fn meta_updates_root_and_css() {
        let out = run(json!({"op":"set_composition_meta","width":1080,"height":1920,"fps":30.0})).unwrap();
        assert!(out.contains("#stage{width:1080px;height:1920px}"));
        assert!(out.contains("data-width=1080 data-height=1920 data-fps=\"30\">"));
    }

    #[test]
    fn errors_and_idempotence() {
        let code = |op| run(op).unwrap_err().code;
        assert_eq!(code(json!({"op":"set_text","element_id":"zz","text":""})), "element-not-found");
        assert_eq!(code(json!({"op":"set_timing","element_id":"a","duration":-1.0})), "invalid-value");
        assert_eq!(code(json!({"op":"remove_effect","element_id":"a","effect_index":0})), "effect-index");
        assert_eq!(code(json!({"op":"add_element","html_snippet":"text"})), "invalid-value");
        assert_eq!(code(json!({"op":"set_style","element_id":"a","property":"color","value":"red;top:0"})), "invalid-value");
        for op in [
            json!({"op":"set_timing","element_id":"a","start":2.0,"duration":3.0}),
            json!({"op":"set_transform","element_id":"b","rotation":15.0,"scale_x":2.0,"opacity":0.5}),
            json!({"op":"add_keyframe","element_id":"b","keyframe":{"property":"opacity","time":1.0,"value":0.5}}),
            json!({"op":"set_expression","element_id":"b","property":"rotation","expression":"time*\"9\""}),
        ] {
            let op: HtmlPatchOp = serde_json::from_value(op).unwrap();
            let once = apply_patch(DOC, &op).unwrap();
            assert_ne!(once, DOC);
            assert_eq!(apply_patch(&once, &op).unwrap(), once);
        }
    }

    #[test]
    fn effects_merge_shorthand() {
        let html = "<div data-composition-id=m><p id=a data-fx=\"gaussian-blur(8); glow\">x</p></div>";
        let op = HtmlPatchOp::RemoveEffect { element_id: "a".into(), effect_index: 0 };
        let out = apply_patch(html, &op).unwrap();
        assert!(!out.contains("data-fx") && out.contains(" data-effect='[{"), "{out}");
        assert_eq!(parse_effect_json(Dom::parse(&out).attr(2, "data-effect").unwrap_or("[]")).unwrap().0.len(), 1, "{out}");
    }

    #[test]
    fn emits_canonical_document() {
        let mut p = Project::new("p");
        let id = p.create_comp("Main", 1920, 1080, rattlefx_engine::model::FrameRate::FPS_30, 5.0);
        let mut solid = Layer::new_solid(10, "Card", 400, 200, [1.0, 0.0, 0.0, 1.0], 5.0);
        solid.transform.opacity.add_keyframe(0.0, PropValue::Scalar(0.0));
        solid.transform.opacity.add_keyframe(1.0, PropValue::Scalar(100.0));
        solid.blend_mode = BlendMode::Screen;
        solid.transform.position.value = PropValue::Vec3([960.0, 540.0, 0.0]);
        let comp = p.comp_by_id_mut(id).unwrap();
        comp.layers = vec![Layer::new_text(11, "Title", "A & B", 1920, 1080, 5.0), solid];
        p.active_comp_id = Some(id);
        let html = emit_html(&p, None).unwrap();
        assert!(html.contains("A &amp; B") && html.contains("data-blend-mode=\"screen\""), "{html}");
        assert!(!html.contains("data-end") && !html.contains("data-layer="));
        let dom = Dom::parse(&html);
        let card = dom.find_by_key("card").unwrap();
        assert!(card < dom.find_by_key("title").unwrap());
        let keys: Vec<HfKeyframeSpec> = serde_json::from_str(dom.attr(card, "data-keyframes").unwrap()).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(dom.attr(card, "style").unwrap().contains("left: 760px; top: 440px; width: 400px"));
    }
}
