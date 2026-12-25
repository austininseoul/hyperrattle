//! Selector matching, specificity, inheritance, `var()` substitution -> [`ComputedStyle`].
//!
//! Declarations are expanded into longhands in cascade order, so the last writer of each longhand wins.
//! An authored shorthand stays in `raw` only while none of its longhands has been overridden.
use std::collections::{BTreeMap, HashMap};

use super::color::parse_color;
use super::parser::{Declaration, Stylesheet, parse_declarations, parse_stylesheet};
use super::values::{
    UnitCtx, parse_angle, parse_bg_image, parse_dim, parse_filters, parse_len, parse_position, parse_shadows,
    parse_time, parse_transform, split_top_level,
};
use super::{
    Align, BgLayer, ComputedStyle, CssAnimation, Dim, Display, FlexDirection, FlexWrap, GridPlacement, LenPct,
    ObjectFit, Position, Rgba, TextAlignCss, TextTransform, TrackSize, WhiteSpace,
};
use crate::dom::selector::Selector;
use crate::dom::{Dom, NodeId};

type Raw = BTreeMap<String, String>;
/// Longhand lookup borrowing from a raw map.
type Get<'f, 'r> = &'f dyn Fn(&str) -> Option<&'r str>;

/// Bounds `var()` expansion, which could otherwise grow exponentially.
const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_VAR_DEPTH: usize = 64;
const MAX_TRACKS: usize = 1000;

/// Computed styles for every element, plus synthesised pseudo-element data.
#[derive(Clone, Debug, Default)]
pub struct StyleMap {
    /// Indexed by `NodeId`; `None` for non-elements and detached nodes.
    pub styles: Vec<Option<ComputedStyle>>,
}

impl StyleMap {
    pub fn get(&self, n: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(n).and_then(Option::as_ref)
    }
}

/// Collects every `<style>` element's text (document order), parsed for `viewport`.
/// `<style>` inside `<template>` is ignored.
pub fn collect_stylesheets(dom: &Dom, viewport: (f64, f64)) -> Vec<Stylesheet> {
    let in_template = |n| std::iter::successors(dom.parent(n), |&p| dom.parent(p)).any(|p| dom.tag(p) == "template");
    dom.descendants(0)
        .into_iter()
        .filter(|&n| dom.tag(n) == "style" && !in_template(n))
        .map(|n| {
            let css = dom.text_content(n);
            match dom.attr(n, "media").filter(|m| !m.trim().is_empty()) {
                Some(media) => parse_stylesheet(&format!("@media {media} {{{css}\n}}"), viewport),
                None => parse_stylesheet(&css, viewport),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Rule index
// ---------------------------------------------------------------------------------------------

struct Entry<'a> {
    selector: &'a Selector,
    decls: &'a [Declaration],
}

/// Selectors bucketed by their rightmost compound; indices are in source order.
#[derive(Default)]
struct RuleIndex<'a> {
    entries: Vec<Entry<'a>>,
    ids: HashMap<&'a str, Vec<usize>>,
    classes: HashMap<&'a str, Vec<usize>>,
    tags: HashMap<String, Vec<usize>>,
    any: Vec<usize>,
}

impl<'a> RuleIndex<'a> {
    fn new(sheets: &'a [Stylesheet], pseudo: Option<&str>) -> Self {
        let mut index = Self::default();
        for rule in sheets.iter().flat_map(|s| &s.rules) {
            for selector in rule.selectors.selectors.iter().filter(|s| s.pseudo_element.as_deref() == pseudo) {
                let i = index.entries.len();
                match selector.index_key() {
                    (Some(id), _, _) => index.ids.entry(id).or_default().push(i),
                    (_, Some(class), _) => index.classes.entry(class).or_default().push(i),
                    (_, _, Some(tag)) => index.tags.entry(tag.to_ascii_lowercase()).or_default().push(i),
                    _ => index.any.push(i),
                }
                index.entries.push(Entry { selector, decls: &rule.decls });
            }
        }
        index
    }

    /// Matching entries, lowest priority first (ignoring importance).
    fn matching(&self, dom: &Dom, n: NodeId) -> Vec<&Entry<'a>> {
        let mut hits = self.any.clone();
        hits.extend(self.tags.get(dom.tag(n)).into_iter().flatten());
        hits.extend(dom.attr(n, "id").and_then(|id| self.ids.get(id)).into_iter().flatten());
        for class in dom.classes(n) {
            hits.extend(self.classes.get(class).into_iter().flatten());
        }
        hits.sort_unstable();
        hits.dedup();
        let mut out: Vec<&Entry> =
            hits.into_iter().filter_map(|i| self.entries.get(i)).filter(|e| e.selector.matches(dom, n)).collect();
        out.sort_by_key(|e| e.selector.specificity);
        out
    }
}

/// Author declarations for a node in application order: normal, inline, important, inline important.
fn ordered<'a>(matched: &[&Entry<'a>], inline: &'a [Declaration]) -> Vec<&'a Declaration> {
    let sheet = || matched.iter().flat_map(|e| e.decls);
    sheet()
        .filter(|d| !d.important)
        .chain(inline.iter().filter(|d| !d.important))
        .chain(sheet().filter(|d| d.important))
        .chain(inline.iter().filter(|d| d.important))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// var()
// ---------------------------------------------------------------------------------------------

/// Byte range of the first `var(...)` call and its interior.
fn find_var(s: &str) -> Option<(usize, usize, &str)> {
    let b = s.as_bytes();
    let mut from = 0;
    let start = loop {
        let at = from + b.get(from..)?.windows(4).position(|w| w.eq_ignore_ascii_case(b"var("))?;
        let glued = at > 0 && b.get(at - 1).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'));
        if !glued {
            break at;
        }
        from = at + 4;
    };
    let (mut depth, mut quote) = (0usize, None);
    let mut i = start + 3;
    while let Some(&c) = b.get(i) {
        match (quote, c) {
            (_, b'\\') => i += 1,
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'(') => depth += 1,
            (None, b')') => {
                depth -= 1;
                if depth == 0 {
                    return Some((start, i + 1, s.get(start + 4..i)?));
                }
            }
            _ => {}
        }
        i += 1;
    }
    // An unclosed function is closed by the end of the value.
    Some((start, s.len(), s.get(start + 4..)?))
}

/// Replaces every `var()`; `None` means invalid at computed-value time.
fn substitute(value: &str, depth: usize, lookup: &mut dyn FnMut(&str, usize) -> Option<String>) -> Option<String> {
    if depth > MAX_VAR_DEPTH {
        return None;
    }
    let mut out = String::new();
    let mut rest = value;
    while let Some((start, end, args)) = find_var(rest) {
        let (name, fallback) = match args.split_once(',') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (args.trim(), None),
        };
        out.push_str(rest.get(..start)?);
        match lookup(name, depth + 1) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&substitute(fallback?, depth + 1, lookup)?),
        }
        if out.len() > MAX_VALUE_BYTES {
            return None;
        }
        rest = rest.get(end..)?;
    }
    out.push_str(rest);
    Some(out)
}

struct VarResolver<'a> {
    own: BTreeMap<&'a str, &'a str>,
    parent: Option<&'a Raw>,
    done: BTreeMap<String, Option<String>>,
    stack: Vec<String>,
    /// Members of a dependency cycle; all of them are invalid, fallback or not.
    cyclic: Vec<String>,
}

impl VarResolver<'_> {
    fn get(&mut self, name: &str, depth: usize) -> Option<String> {
        if let Some(v) = self.done.get(name) {
            return v.clone();
        }
        let inherited = || self.parent.and_then(|p| p.get(name)).cloned();
        let Some(value) = self.own.get(name).copied() else { return inherited() };
        match value.trim().to_ascii_lowercase().as_str() {
            "initial" => return None,
            "inherit" | "unset" | "revert" | "revert-layer" => return inherited(),
            _ => {}
        }
        if let Some(at) = self.stack.iter().position(|s| s == name) {
            self.cyclic.extend(self.stack.iter().skip(at).cloned());
            return None;
        }
        self.stack.push(name.to_string());
        let resolved = substitute(value, depth, &mut |n, d| self.get(n, d));
        self.stack.pop();
        let resolved = resolved.filter(|_| !self.cyclic.iter().any(|c| c == name));
        self.done.insert(name.to_string(), resolved.clone());
        resolved
    }
}

/// Own custom properties resolved against the inherited ones, merged into one map.
fn resolve_custom<'a>(decls: impl Iterator<Item = (&'a str, &'a str)>, parent: Option<&'a Raw>) -> Raw {
    let mut out: Raw = parent
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.starts_with("--"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let own: BTreeMap<&str, &str> = decls.filter(|(n, _)| n.starts_with("--")).collect();
    let names: Vec<&str> = own.keys().copied().collect();
    let mut resolver = VarResolver { own, parent, done: BTreeMap::new(), stack: Vec::new(), cyclic: Vec::new() };
    for name in names {
        match resolver.get(name, 0) {
            Some(v) => out.insert(name.to_string(), v),
            None => out.remove(name),
        };
    }
    out
}

/// Rewrites `em` / `rem` lengths to px, leaving strings, `url()` and identifiers alone.
fn absolutize(value: &str, em: f64, rem: f64) -> String {
    let b = value.as_bytes();
    if !b.windows(2).any(|w| w.eq_ignore_ascii_case(b"em")) {
        return value.to_string();
    }
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let ident = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_') || *c >= 128);
    let mut out = String::with_capacity(value.len());
    let (mut i, mut copied) = (0, 0);
    while let Some(&c) = b.get(i) {
        if c == b'"' || c == b'\'' {
            i += 1;
            while let Some(&d) = b.get(i) {
                i += 1;
                match d {
                    b'\\' => i += 1,
                    _ if d == c => break,
                    _ => {}
                }
            }
        } else if digit(i) || (c == b'.' && digit(i + 1)) {
            let start = i;
            while digit(i) || (b.get(i) == Some(&b'.') && digit(i + 1)) {
                i += 1;
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                if digit(i + 1 + sign) {
                    i += 1 + sign;
                    while digit(i) {
                        i += 1;
                    }
                }
            }
            let number = value.get(start..i).and_then(|n| n.parse::<f64>().ok());
            let unit_start = i;
            while ident(i) {
                i += 1;
            }
            let factor = match value.get(unit_start..i) {
                Some(u) if u.eq_ignore_ascii_case("em") => em,
                Some(u) if u.eq_ignore_ascii_case("rem") => rem,
                _ => continue,
            };
            if let Some(n) = number {
                out.push_str(value.get(copied..start).unwrap_or(""));
                out.push_str(&format!("{}px", n * factor));
                copied = i;
            }
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'#' || c >= 128 {
            let start = i;
            i += 1;
            while ident(i) {
                i += 1;
            }
            if b.get(i) == Some(&b'(') && b.get(start..i).is_some_and(|w| w.eq_ignore_ascii_case(b"url")) {
                while b.get(i).is_some_and(|&d| d != b')') {
                    i += 1;
                }
            }
        } else {
            i += 1;
        }
    }
    out.push_str(value.get(copied..).unwrap_or(""));
    out
}

// ---------------------------------------------------------------------------------------------
// Shorthands
// ---------------------------------------------------------------------------------------------

const BORDER: [&str; 12] = [
    "border-top-width", "border-right-width", "border-bottom-width", "border-left-width",
    "border-top-style", "border-right-style", "border-bottom-style", "border-left-style",
    "border-top-color", "border-right-color", "border-bottom-color", "border-left-color",
];
const RADII: [&str; 4] =
    ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];
const MARGIN: [&str; 4] = ["margin-top", "margin-right", "margin-bottom", "margin-left"];
const PADDING: [&str; 4] = ["padding-top", "padding-right", "padding-bottom", "padding-left"];
const INSET: [&str; 4] = ["top", "right", "bottom", "left"];
const ANIMATION: [&str; 8] = [
    "animation-name", "animation-duration", "animation-delay", "animation-timing-function",
    "animation-iteration-count", "animation-direction", "animation-fill-mode", "animation-play-state",
];

/// Every supported shorthand with the longhands it sets, in the order `expand` emits them.
const SHORTHANDS: &[(&str, &[&str])] = &[
    ("margin", &MARGIN),
    ("margin-inline", &["margin-left", "margin-right"]),
    ("margin-block", &["margin-top", "margin-bottom"]),
    ("padding", &PADDING),
    ("padding-inline", &["padding-left", "padding-right"]),
    ("padding-block", &["padding-top", "padding-bottom"]),
    ("inset", &INSET),
    ("inset-inline", &["left", "right"]),
    ("inset-block", &["top", "bottom"]),
    ("border", &BORDER),
    ("border-width", &["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"]),
    ("border-style", &["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"]),
    ("border-color", &["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"]),
    ("border-top", &["border-top-width", "border-top-style", "border-top-color"]),
    ("border-right", &["border-right-width", "border-right-style", "border-right-color"]),
    ("border-bottom", &["border-bottom-width", "border-bottom-style", "border-bottom-color"]),
    ("border-left", &["border-left-width", "border-left-style", "border-left-color"]),
    ("outline", &["outline-width", "outline-style", "outline-color"]),
    (
        "border-inline",
        &[
            "border-left-width", "border-right-width", "border-left-style", "border-right-style",
            "border-left-color", "border-right-color",
        ],
    ),
    (
        "border-block",
        &[
            "border-top-width", "border-bottom-width", "border-top-style", "border-bottom-style",
            "border-top-color", "border-bottom-color",
        ],
    ),
    ("border-radius", &RADII),
    ("flex", &["flex-grow", "flex-shrink", "flex-basis"]),
    ("flex-flow", &["flex-direction", "flex-wrap"]),
    ("gap", &["row-gap", "column-gap"]),
    ("place-items", &["align-items", "justify-items"]),
    ("place-content", &["align-content", "justify-content"]),
    ("place-self", &["align-self", "justify-self"]),
    ("overflow", &["overflow-x", "overflow-y"]),
    ("grid-column", &["grid-column-start", "grid-column-end"]),
    ("grid-row", &["grid-row-start", "grid-row-end"]),
    ("grid-area", &["grid-row-start", "grid-column-start", "grid-row-end", "grid-column-end"]),
    ("grid-template", &["grid-template-rows", "grid-template-columns", "grid-template-areas"]),
    (
        "grid",
        &[
            "grid-template-rows", "grid-template-columns", "grid-template-areas", "grid-auto-flow",
            "grid-auto-rows", "grid-auto-columns",
        ],
    ),
    ("font", &["font-style", "font-weight", "font-size", "line-height", "font-family"]),
    (
        "background",
        &[
            "background-image", "background-position", "background-size", "background-repeat",
            "background-clip", "background-color",
        ],
    ),
    (
        "text-decoration",
        &["text-decoration-line", "text-decoration-style", "text-decoration-color", "text-decoration-thickness"],
    ),
    ("-webkit-text-stroke", &["-webkit-text-stroke-width", "-webkit-text-stroke-color"]),
    ("animation", &ANIMATION),
];

fn longhands(name: &str) -> Option<&'static [&'static str]> {
    SHORTHANDS.iter().find(|(n, _)| *n == name).map(|(_, l)| *l)
}

/// Maps vendor-prefixed and (LTR, horizontal) logical names to the canonical property.
fn canonical(name: &str) -> &str {
    let name = match name.strip_prefix("-webkit-").or_else(|| name.strip_prefix("-moz-")) {
        Some(n) if !(n.starts_with("text-") || n.starts_with("box-orient") || n.starts_with("font-smoothing")) => n,
        _ => name,
    };
    match name {
        "margin-inline-start" => "margin-left",
        "margin-inline-end" => "margin-right",
        "margin-block-start" => "margin-top",
        "margin-block-end" => "margin-bottom",
        "padding-inline-start" => "padding-left",
        "padding-inline-end" => "padding-right",
        "padding-block-start" => "padding-top",
        "padding-block-end" => "padding-bottom",
        "inset-inline-start" => "left",
        "inset-inline-end" => "right",
        "inset-block-start" => "top",
        "inset-block-end" => "bottom",
        "border-inline-start" => "border-left",
        "border-inline-end" => "border-right",
        "border-block-start" => "border-top",
        "border-block-end" => "border-bottom",
        "border-start-start-radius" => "border-top-left-radius",
        "border-start-end-radius" => "border-top-right-radius",
        "border-end-end-radius" => "border-bottom-right-radius",
        "border-end-start-radius" => "border-bottom-left-radius",
        "inline-size" => "width",
        "block-size" => "height",
        "min-inline-size" => "min-width",
        "min-block-size" => "min-height",
        "max-inline-size" => "max-width",
        "max-block-size" => "max-height",
        "grid-gap" => "gap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        "word-wrap" => "overflow-wrap",
        n => n,
    }
}

const LINE_STYLES: [&str; 10] =
    ["none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"];
const FONT_SIZES: [(&str, f64); 8] = [
    ("xx-small", 9.0), ("x-small", 10.0), ("small", 13.0), ("medium", 16.0),
    ("large", 18.0), ("x-large", 24.0), ("xx-large", 32.0), ("xxx-large", 48.0),
];

fn is_len(v: &str) -> bool {
    parse_len(v, &UnitCtx::default()).is_some()
}

fn is_color(v: &str) -> bool {
    let v = v.to_ascii_lowercase();
    v.contains("currentcolor") || parse_color(&v).is_some()
}

fn is_font_size(v: &str) -> bool {
    let v = v.to_ascii_lowercase();
    v == "smaller" || v == "larger" || FONT_SIZES.iter().any(|(k, _)| *k == v) || is_len(&v)
}

fn is_line_width(v: &str) -> bool {
    matches!(v.to_ascii_lowercase().as_str(), "thin" | "medium" | "thick") || is_len(v)
}

/// Rejects values a browser would drop at parse time, so that an earlier fallback declaration survives.
fn valid(name: &str, value: &str) -> bool {
    match name {
        "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" | "flex-basis" | "top"
        | "right" | "bottom" | "left" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            matches!(value, "none" | "content") || parse_dim(value, &UnitCtx::default()).is_some()
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => is_len(value),
        "row-gap" | "column-gap" | "letter-spacing" => value.eq_ignore_ascii_case("normal") || is_len(value),
        "color" | "background-color" | "border-top-color" | "border-right-color" | "border-bottom-color"
        | "border-left-color" | "-webkit-text-fill-color" | "-webkit-text-stroke-color" => is_color(value),
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width"
        | "-webkit-text-stroke-width" => is_line_width(value),
        "font-size" => is_font_size(value),
        "display" => display(value).is_some(),
        "line-height" => {
            value.eq_ignore_ascii_case("normal") || value.parse::<f64>().is_ok_and(f64::is_finite) || is_len(value)
        }
        "opacity" => number_or_pct(value).is_some(),
        _ => true,
    }
}

fn sides(value: &str) -> Option<Vec<String>> {
    let t = split_top_level(value, ' ');
    let [a, rest @ ..] = t.as_slice() else { return None };
    let b = rest.first().unwrap_or(a);
    let c = rest.get(1).unwrap_or(a);
    let d = rest.get(2).unwrap_or(b);
    (t.len() <= 4).then(|| vec![a.clone(), b.clone(), c.clone(), d.clone()])
}

fn pair(value: &str) -> Option<Vec<String>> {
    let t = split_top_level(value, ' ');
    let a = t.first()?;
    (t.len() <= 2).then(|| vec![a.clone(), t.get(1).unwrap_or(a).clone()])
}

/// `width style color` in any order.
fn border_parts(value: &str) -> Option<[String; 3]> {
    let mut out = ["medium".to_string(), "none".to_string(), "currentcolor".to_string()];
    for t in split_top_level(value, ' ') {
        let lower = t.to_ascii_lowercase();
        if LINE_STYLES.contains(&lower.as_str()) {
            out[1] = lower;
        } else if is_line_width(&t) {
            out[0] = t;
        } else if is_color(&t) {
            out[2] = t;
        } else {
            return None;
        }
    }
    Some(out)
}

fn expand_flex(value: &str) -> Option<Vec<String>> {
    let s = |a: &str, b: &str, c: &str| Some(vec![a.to_string(), b.to_string(), c.to_string()]);
    match value.to_ascii_lowercase().as_str() {
        "none" => return s("0", "0", "auto"),
        "auto" => return s("1", "1", "auto"),
        _ => {}
    }
    let (mut numbers, mut basis) = (Vec::new(), None);
    for t in split_top_level(value, ' ') {
        if numbers.len() < 2 && t.parse::<f64>().is_ok() {
            numbers.push(t);
        } else if basis.is_none() && valid("flex-basis", &t) {
            basis = Some(t);
        } else {
            return None;
        }
    }
    let grow = numbers.first().map_or("1", String::as_str);
    let shrink = numbers.get(1).map_or("1", String::as_str);
    s(grow, shrink, basis.as_deref().unwrap_or("0%"))
}

fn expand_font(value: &str) -> Option<Vec<String>> {
    // `16px / 1.5` and `16px/1.5` are equivalent.
    let spaced = split_top_level(value, '/').join("/");
    let tokens = split_top_level(&spaced, ' ');
    let (mut style, mut weight) = ("normal".to_string(), "normal".to_string());
    for (i, t) in tokens.iter().enumerate() {
        let lower = t.to_ascii_lowercase();
        let parts = split_top_level(t, '/');
        match lower.as_str() {
            "italic" | "oblique" => style = lower,
            "bold" | "bolder" | "lighter" => weight = lower,
            "normal" | "small-caps" | "condensed" | "expanded" => {}
            _ if lower.parse::<f64>().is_ok_and(|w| (1.0..=1000.0).contains(&w)) => weight = lower,
            _ => {
                let size = parts.first().filter(|s| is_font_size(s))?;
                let line = parts.get(1).map_or("normal", String::as_str);
                let family = tokens.get(i + 1..)?.join(" ");
                return (!family.is_empty()).then(|| vec![style, weight, size.clone(), line.to_string(), family]);
            }
        }
    }
    None
}

fn expand_background(value: &str) -> Option<Vec<String>> {
    let layers = split_top_level(value, ',');
    let mut lists: [Vec<String>; 5] = Default::default();
    let mut color = "transparent".to_string();
    for layer in &layers {
        let halves = split_top_level(layer, '/');
        let (mut image, mut position) = ("none".to_string(), Vec::new());
        let (mut size, mut repeat, mut boxes) = (Vec::new(), Vec::new(), Vec::new());
        for (half, text) in halves.iter().enumerate() {
            for t in split_top_level(text, ' ') {
                let lower = t.to_ascii_lowercase();
                let is_size = half == 1 && size.len() < 2;
                match lower.as_str() {
                    "none" => {}
                    "cover" | "contain" | "auto" if is_size => size.push(lower),
                    "left" | "right" | "top" | "bottom" | "center" => position.push(lower),
                    "repeat" | "no-repeat" | "repeat-x" | "repeat-y" | "space" | "round" => repeat.push(lower),
                    "scroll" | "fixed" | "local" => {}
                    "border-box" | "padding-box" | "content-box" | "text" => boxes.push(lower),
                    _ if is_len(&t) => if is_size { size.push(t) } else { position.push(t) },
                    _ if is_color(&t) => color = t,
                    _ if lower.starts_with("url(") || lower.contains("gradient(") || lower.contains("image-set(") => {
                        image = t;
                    }
                    _ => return None,
                }
            }
        }
        let or = |v: Vec<String>, d: &str| if v.is_empty() { d.to_string() } else { v.join(" ") };
        // One box sets both origin and clip; of two, the second is the clip.
        let clip = boxes.pop().unwrap_or_else(|| "border-box".to_string());
        for (list, v) in
            lists.iter_mut().zip([image, or(position, "0% 0%"), or(size, "auto"), or(repeat, "repeat"), clip])
        {
            list.push(v);
        }
    }
    let mut out: Vec<String> = lists.iter().map(|l| l.join(", ")).collect();
    out.push(color);
    Some(out)
}

fn expand_animation(value: &str) -> Option<Vec<String>> {
    let mut lists: [Vec<String>; 8] = Default::default();
    for item in split_top_level(value, ',') {
        let mut v = ["none", "0s", "0s", "ease", "1", "normal", "none", "running"].map(str::to_string);
        let mut times = 0;
        for t in split_top_level(&item, ' ') {
            let lower = t.to_ascii_lowercase();
            let slot = match lower.as_str() {
                "none" => continue,
                "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" => 3,
                "infinite" => 4,
                "normal" | "reverse" | "alternate" | "alternate-reverse" => 5,
                "forwards" | "backwards" | "both" => 6,
                "running" | "paused" => 7,
                _ if lower.ends_with(')') => 3,
                _ if lower.parse::<f64>().is_ok() => 4,
                _ if parse_time(&lower).is_some() => {
                    times += 1;
                    if times == 1 { 1 } else { 2 }
                }
                _ => 0,
            };
            if let Some(s) = v.get_mut(slot) {
                *s = if slot == 0 { t } else { lower };
            }
        }
        for (list, v) in lists.iter_mut().zip(v) {
            list.push(v);
        }
    }
    Some(lists.iter().map(|l| l.join(", ")).collect())
}

fn expand_text_decoration(value: &str) -> Option<Vec<String>> {
    let mut line = Vec::new();
    let mut rest = ["solid", "currentcolor", "auto"].map(str::to_string);
    for t in split_top_level(value, ' ') {
        let lower = t.to_ascii_lowercase();
        match lower.as_str() {
            "none" => {}
            "underline" | "overline" | "line-through" | "blink" => line.push(lower),
            "solid" | "double" | "dotted" | "dashed" | "wavy" => rest[0] = lower,
            "auto" | "from-font" => rest[2] = lower,
            _ if is_len(&t) => rest[2] = t,
            _ if is_color(&t) => rest[1] = t,
            _ => return None,
        }
    }
    let line = if line.is_empty() { "none".to_string() } else { line.join(" ") };
    Some(std::iter::once(line).chain(rest).collect())
}

/// Missing grid lines repeat a custom identifier and are `auto` otherwise.
fn grid_lines(value: &str, order: &[(usize, usize)]) -> Option<Vec<String>> {
    let given = split_top_level(value, '/');
    let mut out: Vec<String> = Vec::new();
    for &(at, from) in order {
        let line = given.get(at).cloned().or_else(|| out.get(from).filter(|l| is_area_name(l)).cloned());
        out.push(line.unwrap_or_else(|| "auto".to_string()));
    }
    (!given.is_empty() && given.len() <= order.len()).then_some(out)
}

fn is_area_name(line: &str) -> bool {
    line != "auto" && !line.contains(' ') && line.parse::<i32>().is_err()
}

fn expand_grid_template(value: &str) -> Vec<String> {
    let halves = split_top_level(value, '/');
    let rows = halves.first().map_or("none", String::as_str);
    let columns = halves.get(1).map_or("none", String::as_str);
    let (areas, sizes): (Vec<String>, Vec<String>) =
        split_top_level(rows, ' ').into_iter().partition(|t| t.starts_with(['"', '\'']));
    let or_none = |v: Vec<String>| if v.is_empty() { "none".to_string() } else { v.join(" ") };
    vec![or_none(sizes), columns.to_string(), or_none(areas)]
}

fn expand_grid(value: &str) -> Vec<String> {
    let halves = split_top_level(value, '/');
    let auto = |s: &str| {
        let rest: Vec<String> =
            split_top_level(s, ' ').into_iter().filter(|t| t != "auto-flow" && t != "dense").collect();
        if rest.is_empty() { "auto".to_string() } else { rest.join(" ") }
    };
    let s = str::to_string;
    match halves.as_slice() {
        [rows, columns] if rows.contains("auto-flow") => {
            vec![s("none"), columns.clone(), s("none"), s("row"), auto(rows), s("auto")]
        }
        [rows, columns] if columns.contains("auto-flow") => {
            vec![rows.clone(), s("none"), s("none"), s("column"), s("auto"), auto(columns)]
        }
        _ => {
            let mut out = expand_grid_template(value);
            out.extend([s("row"), s("auto"), s("auto")]);
            out
        }
    }
}

/// Values for `longhands(name)`, or `None` when the shorthand is invalid.
fn expand(name: &str, value: &str) -> Option<Vec<String>> {
    match name {
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color" => sides(value),
        "border-radius" => sides(split_top_level(value, '/').first()?),
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block"
        | "gap" | "overflow" => pair(value),
        "place-items" | "place-content" | "place-self" => {
            let t = split_top_level(value, ' ');
            Some(vec![t.first()?.clone(), t.last()?.clone()])
        }
        "border" => border_parts(value).map(|p| p.iter().flat_map(|v| vec![v.clone(); 4]).collect()),
        "border-inline" | "border-block" => {
            border_parts(value).map(|p| p.iter().flat_map(|v| vec![v.clone(); 2]).collect())
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" | "outline" => border_parts(value).map(Vec::from),
        "flex" => expand_flex(value),
        "flex-flow" => {
            let (wrap, direction): (Vec<_>, Vec<_>) =
                split_top_level(value, ' ').into_iter().partition(|t| t.contains("wrap"));
            Some(vec![
                direction.first().map_or("row", String::as_str).to_string(),
                wrap.first().map_or("nowrap", String::as_str).to_string(),
            ])
        }
        "grid-column" | "grid-row" => grid_lines(value, &[(0, 0), (1, 0)]),
        "grid-area" => grid_lines(value, &[(0, 0), (1, 0), (2, 0), (3, 1)]),
        "grid-template" => Some(expand_grid_template(value)),
        "grid" => Some(expand_grid(value)),
        "font" => expand_font(value),
        "background" => expand_background(value),
        "text-decoration" => expand_text_decoration(value),
        "-webkit-text-stroke" => {
            let mut out = vec!["0".to_string(), "currentcolor".to_string()];
            for t in split_top_level(value, ' ') {
                let slot = usize::from(!is_line_width(&t));
                if let Some(s) = out.get_mut(slot) {
                    *s = t;
                }
            }
            Some(out)
        }
        "animation" => expand_animation(value),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Cascade
// ---------------------------------------------------------------------------------------------

/// Inherited properties with their initial values.
const INHERITED: &[(&str, &str)] = &[
    ("color", "black"), ("font-family", "Inter"), ("font-size", "16px"), ("font-weight", "400"),
    ("font-style", "normal"), ("font-stretch", "normal"), ("font-variant", "normal"),
    ("font-variant-numeric", "normal"), ("font-feature-settings", "normal"), ("font-variation-settings", "normal"),
    ("font-kerning", "auto"), ("line-height", "normal"), ("letter-spacing", "normal"), ("word-spacing", "normal"),
    ("text-align", "start"), ("text-align-last", "auto"), ("text-indent", "0"), ("text-transform", "none"),
    ("text-shadow", "none"), ("text-rendering", "auto"), ("text-wrap", "wrap"), ("white-space", "normal"),
    ("word-break", "normal"), ("overflow-wrap", "normal"), ("hyphens", "manual"), ("tab-size", "8"),
    ("visibility", "visible"), ("cursor", "auto"), ("pointer-events", "auto"), ("direction", "ltr"),
    ("writing-mode", "horizontal-tb"), ("quotes", "auto"), ("list-style", "disc"), ("list-style-type", "disc"),
    ("list-style-position", "outside"), ("border-collapse", "separate"), ("border-spacing", "0"),
    ("image-rendering", "auto"), ("-webkit-text-stroke-width", "0"), ("-webkit-text-stroke-color", "currentcolor"),
    ("-webkit-text-fill-color", "currentcolor"), ("-webkit-font-smoothing", "auto"), ("paint-order", "normal"),
    ("fill", "black"), ("fill-opacity", "1"), ("fill-rule", "nonzero"), ("clip-rule", "nonzero"),
    ("stroke", "none"), ("stroke-width", "1"), ("stroke-opacity", "1"), ("stroke-linecap", "butt"),
    ("stroke-linejoin", "miter"), ("stroke-miterlimit", "4"), ("stroke-dasharray", "none"),
    ("stroke-dashoffset", "0"), ("text-anchor", "start"),
];

fn initial_of_inherited(name: &str) -> Option<&'static str> {
    INHERITED.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

/// User-agent declarations; shorthands are allowed.
fn ua_style(dom: &Dom, n: NodeId) -> Vec<(&'static str, &'static str)> {
    let tag = dom.tag(n);
    let mut out = vec![(
        "display",
        match tag {
            "html" | "body" | "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "dl"
            | "dt" | "dd" | "section" | "article" | "aside" | "header" | "footer" | "main" | "nav" | "figure"
            | "figcaption" | "blockquote" | "pre" | "hr" | "form" | "fieldset" | "legend" | "address" | "details"
            | "summary" | "center" | "hgroup" | "search" | "menu" | "optgroup" | "option" => "block",
            "table" => "table",
            "thead" | "tbody" | "tfoot" => "table-row-group",
            "tr" => "table-row",
            "td" | "th" => "table-cell",
            "caption" => "table-caption",
            "img" | "svg" | "video" | "canvas" | "iframe" | "object" | "embed" | "button" | "input" | "select"
            | "textarea" | "meter" | "progress" => "inline-block",
            "script" | "style" | "template" | "head" | "title" | "audio" | "meta" | "link" | "base" | "noscript"
            | "param" | "source" | "track" | "datalist" | "area" | "dialog" => "none",
            _ => "inline",
        },
    )];
    let extra: &[(&str, &str)] = match tag {
        "body" => &[("margin", "8px")],
        "p" | "dl" => &[("margin", "1em 0")],
        "h1" => &[("font-size", "2em"), ("font-weight", "bold"), ("margin", "0.67em 0")],
        "h2" => &[("font-size", "1.5em"), ("font-weight", "bold"), ("margin", "0.83em 0")],
        "h3" => &[("font-size", "1.17em"), ("font-weight", "bold"), ("margin", "1em 0")],
        "h4" => &[("font-weight", "bold"), ("margin", "1.33em 0")],
        "h5" => &[("font-size", "0.83em"), ("font-weight", "bold"), ("margin", "1.67em 0")],
        "h6" => &[("font-size", "0.67em"), ("font-weight", "bold"), ("margin", "2.33em 0")],
        "ul" | "ol" | "menu" => {
            if std::iter::successors(dom.parent(n), |&p| dom.parent(p)).any(|p| matches!(dom.tag(p), "ul" | "ol")) {
                &[("padding-left", "40px")]
            } else {
                &[("margin", "1em 0"), ("padding-left", "40px")]
            }
        }
        "dd" => &[("margin-left", "40px")],
        "blockquote" | "figure" => &[("margin", "1em 40px")],
        "pre" => &[("font-family", "monospace"), ("white-space", "pre"), ("margin", "1em 0")],
        "code" | "kbd" | "samp" | "tt" => &[("font-family", "monospace")],
        "b" | "strong" => &[("font-weight", "bolder")],
        "th" => &[("font-weight", "bold"), ("text-align", "center"), ("padding", "1px")],
        "td" => &[("padding", "1px")],
        "i" | "em" | "cite" | "var" | "dfn" | "address" => &[("font-style", "italic")],
        "small" | "sub" | "sup" => &[("font-size", "smaller")],
        "u" | "ins" => &[("text-decoration", "underline")],
        "s" | "strike" | "del" => &[("text-decoration", "line-through")],
        "mark" => &[("background-color", "yellow"), ("color", "black")],
        "center" | "caption" => &[("text-align", "center")],
        "hr" => &[("border", "1px inset gray"), ("margin", "0.5em auto"), ("color", "gray")],
        "a" if dom.has_attr(n, "href") => &[("color", "#0000ee"), ("text-decoration", "underline")],
        "button" => &[
            ("font", "400 13.3333px Arial"), ("color", "black"), ("text-align", "center"), ("padding", "1px 6px"),
            ("border", "2px outset black"), ("background-color", "#efefef"), ("box-sizing", "border-box"),
            ("letter-spacing", "normal"), ("text-transform", "none"), ("text-shadow", "none"),
        ],
        "input" | "textarea" | "select" => &[
            ("font", "400 13.3333px Arial"), ("color", "black"), ("text-align", "start"), ("padding", "1px 2px"),
            ("border", "2px inset #767676"), ("background-color", "white"), ("letter-spacing", "normal"),
            ("text-transform", "none"), ("text-shadow", "none"),
        ],
        _ => &[],
    };
    out.extend_from_slice(extra);
    if dom.has_attr(n, "hidden") || (tag == "input" && dom.attr(n, "type") == Some("hidden")) {
        out.push(("display", "none"));
    }
    out
}

/// The element's own (not inherited) longhands plus still-accurate authored shorthands.
#[derive(Clone, Default)]
struct Own {
    map: Raw,
    shorthands: Vec<&'static str>,
}

impl Own {
    fn drop_stale_shorthands(&mut self, longhand: &str) {
        let map = &mut self.map;
        self.shorthands.retain(|s| {
            let stale = longhands(s).is_some_and(|l| l.contains(&longhand));
            if stale {
                map.remove(*s);
            }
            !stale
        });
    }

    fn set(&mut self, name: &str, value: Option<String>) {
        self.drop_stale_shorthands(name);
        match value {
            Some(v) => self.map.insert(name.to_string(), v),
            None => self.map.remove(name),
        };
    }

    /// CSS-wide keyword for one longhand. An inherited property missing from `map` inherits.
    fn keyword(&mut self, name: &str, keyword: &str, parent: Option<&Raw>, ua: &Raw) {
        let inherited = initial_of_inherited(name);
        let value = match keyword {
            "inherit" if inherited.is_none() => parent.and_then(|p| p.get(name)).cloned(),
            "initial" => inherited.map(str::to_string),
            "revert" | "revert-layer" => ua.get(name).cloned(),
            _ => None,
        };
        self.set(name, value);
    }

    fn apply(&mut self, name: &str, value: &str, had_var: bool, parent: Option<&Raw>, ua: &Raw) {
        let name = canonical(name);
        let value = value.trim();
        let lower = value.to_ascii_lowercase();
        let wide = matches!(lower.as_str(), "inherit" | "initial" | "unset" | "revert" | "revert-layer");
        if name == "all" {
            if wide {
                *self = Self::default();
                if lower.starts_with("revert") {
                    self.map = ua.clone();
                }
            }
            return;
        }
        let list = longhands(name);
        if wide {
            for l in list.unwrap_or(&[name]) {
                self.keyword(l, &lower, parent, ua);
            }
            return;
        }
        let expanded = match list {
            Some(list) => expand(name, value).map(|v| list.iter().copied().zip(v).collect::<Vec<_>>()),
            None => Some(vec![(name, value.to_string())]),
        };
        match expanded.filter(|e| e.iter().all(|(n, v)| valid(n, v))) {
            Some(pairs) => {
                for (n, v) in pairs {
                    self.set(n, Some(v));
                }
                if let Some((s, _)) = SHORTHANDS.iter().find(|(s, _)| *s == name && *s != "font") {
                    self.map.insert(name.to_string(), value.to_string());
                    self.shorthands.push(s);
                }
            }
            // Only discovered at computed-value time, so earlier declarations are already gone.
            None if had_var => {
                for l in list.unwrap_or(&[name]) {
                    self.keyword(l, "unset", parent, ua);
                }
            }
            None => {}
        }
    }
}

fn font_size_px(value: &str, parent: f64, ctx: &UnitCtx) -> f64 {
    let lower = value.trim().to_ascii_lowercase();
    let px = match lower.as_str() {
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => match FONT_SIZES.iter().find(|(k, _)| *k == lower) {
            Some((_, px)) => *px,
            None => parse_len(&lower, ctx).map_or(parent, |l| l.resolve(parent)),
        },
    };
    if px.is_finite() { px.max(0.0) } else { parent }
}

fn font_weight(value: &str, parent: u32) -> u32 {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => 400,
        "bold" => 700,
        "bolder" => match parent {
            0..350 => 400,
            350..550 => 700,
            _ => parent.max(900),
        },
        "lighter" => match parent {
            0..550 => parent.min(100),
            550..750 => 400,
            _ => 700,
        },
        v => v.parse::<f64>().ok().filter(|w| w.is_finite()).map_or(parent, |w| w.clamp(1.0, 1000.0) as u32),
    }
}

/// `grid-template-areas` name -> `[row-start, row-end, column-start, column-end]` lines.
fn area_lines(areas: &str, name: &str) -> Option<[usize; 4]> {
    let mut found: Option<[usize; 4]> = None;
    for (r, row) in split_top_level(areas, ' ').iter().enumerate() {
        for (c, _) in row.trim_matches(['"', '\'']).split_whitespace().enumerate().filter(|(_, w)| *w == name) {
            let b = found.get_or_insert([r + 1, r + 2, c + 1, c + 2]);
            *b = [b[0].min(r + 1), b[1].max(r + 2), b[2].min(c + 1), b[3].max(c + 2)];
        }
    }
    found
}

/// Replaces `auto-fit` / `auto-fill` counts: `TrackSize` cannot express them, so they are fixed here from
/// the estimated container width.
fn resolve_auto_repeat(value: &str, avail: f64, gap: f64, children: usize, ctx: &UnitCtx) -> String {
    split_top_level(value, ' ')
        .into_iter()
        .map(|token| {
            let lower = token.to_ascii_lowercase();
            let Some((count, list)) =
                lower.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')).and_then(|r| r.split_once(','))
            else {
                return token;
            };
            let fit = count.trim() == "auto-fit";
            if !fit && count.trim() != "auto-fill" {
                return token;
            }
            let period: f64 = parse_tracks(list, ctx)
                .iter()
                .map(|t| match t {
                    TrackSize::Len(l) | TrackSize::MinMaxFr(l, _) | TrackSize::MinMaxLen(l, _) => l.resolve(avail),
                    _ => 0.0,
                } + gap)
                .sum();
            let mut n = if period > 0.0 { ((avail + gap) / period + 1e-6).floor().max(1.0) as usize } else { 1 };
            if fit {
                n = n.min(children.max(1));
            }
            format!("repeat({}, {})", n.min(MAX_TRACKS), list.trim())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct Cascade<'a> {
    dom: &'a Dom,
    /// `dom` without synthesised pseudo-elements, which must not affect `:first-child`, `+`, `:empty`, ...
    matching_dom: &'a Dom,
    index: RuleIndex<'a>,
    root_vars: &'a BTreeMap<String, String>,
    viewport: (f64, f64),
    root_font_size: f64,
    /// Estimated content width per node, used only for `auto-fit` / `auto-fill`.
    widths: Vec<f64>,
}

impl Cascade<'_> {
    fn node(&mut self, n: NodeId, parent: Option<&ComputedStyle>) -> ComputedStyle {
        let dom = self.dom;
        let parent_raw = parent.map(|p| &p.raw);
        let inline = dom.attr(n, "style").map(parse_declarations).unwrap_or_default();
        let matched =
            if dom.has_attr(n, "data-hf-pseudo") { Vec::new() } else { self.index.matching(self.matching_dom, n) };
        let decls = ordered(&matched, &inline);

        let root_vars = self.root_vars.iter().filter(|_| parent.is_none()).map(|(k, v)| (k.as_str(), v.as_str()));
        let authored = decls.iter().map(|d| (d.name.as_str(), d.value.as_str()));
        let vars = resolve_custom(root_vars.chain(authored), parent_raw);

        let mut own = Own::default();
        let empty = Raw::new();
        for (name, value) in ua_style(dom, n) {
            own.apply(name, value, false, parent_raw, &empty);
        }
        // `raw` should only report authored shorthands.
        for s in std::mem::take(&mut own.shorthands) {
            own.map.remove(s);
        }
        let ua = own.map.clone();
        if matches!(dom.tag(n), "img" | "video" | "svg" | "canvas") {
            for name in ["width", "height"] {
                if let Some(v) = dom.attr(n, name).map(str::trim) {
                    let px = v.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| format!("{v}px"));
                    own.apply(name, px.as_deref().unwrap_or(v), false, parent_raw, &ua);
                }
            }
        }
        if matches!(dom.tag(n), "svg" | "g" | "text" | "tspan" | "textpath") {
            for name in ["font-size", "letter-spacing"] {
                if let Some(v) = dom.attr(n, name).map(str::trim).filter(|s| !s.is_empty()) {
                    let px = v.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| format!("{v}px"));
                    own.apply(name, px.as_deref().unwrap_or(v), false, parent_raw, &ua);
                }
            }
            if let Some(v) = dom.attr(n, "font-family").map(str::trim).filter(|s| !s.is_empty()) {
                own.apply("font-family", v, false, parent_raw, &ua);
            }
        }
        for d in decls.iter().filter(|d| !d.name.starts_with("--")) {
            if find_var(&d.value).is_none() {
                own.apply(&d.name, &d.value, false, parent_raw, &ua);
            } else {
                let value = substitute(&d.value, 0, &mut |name, _| vars.get(name).cloned());
                // An unresolvable value behaves as `unset`.
                own.apply(&d.name, value.as_deref().unwrap_or("unset"), true, parent_raw, &ua);
            }
        }
        let mut own = own.map;
        self.compute(n, parent, &mut own);

        let mut raw = vars;
        for (k, v) in parent_raw.into_iter().flatten() {
            if initial_of_inherited(k).is_some() && !own.contains_key(k) {
                raw.insert(k.clone(), v.clone());
            }
        }
        raw.append(&mut own);
        let style = typed(raw, self.viewport);
        self.record_width(n, &style);
        style
    }

    /// Resolves everything that depends on the parent or the tree: font size, `em`, weights, blockification,
    /// decoration propagation, and grid names / automatic repetition.
    fn compute(&mut self, n: NodeId, parent: Option<&ComputedStyle>, own: &mut Raw) {
        let dom = self.dom;
        let parent_fs = parent.map_or(16.0, |p| p.font_size);
        let mut ctx = UnitCtx {
            font_size: parent_fs,
            root_font_size: self.root_font_size,
            viewport: self.viewport,
            ..UnitCtx::default()
        };
        // Browsers scale the default size by 13/16 when the family is exactly `monospace`.
        let mono = own.get("font-family").is_some_and(|f| f == "monospace");
        let parent_mono = parent.is_some_and(|p| p.font_family == "monospace");
        let fs = match own.get("font-size") {
            Some(v) => font_size_px(v, parent_fs, &ctx),
            None if mono && !parent_mono => parent_fs * 0.8125,
            None => parent_fs,
        };
        own.insert("font-size".into(), format!("{fs}px"));
        ctx.font_size = fs;
        if dom.tag(n) == "html" {
            self.root_font_size = fs;
            ctx.root_font_size = fs;
        }
        let literal = |k: &str| matches!(k, "font-size" | "font-family" | "content");
        for (_, v) in own.iter_mut().filter(|(k, _)| !literal(k)) {
            *v = absolutize(v, fs, ctx.root_font_size);
        }
        // Percentages of the font size must not be re-resolved by descendants.
        for k in ["line-height", "letter-spacing"] {
            if let Some(v) = own.get_mut(k)
                && v.parse::<f64>().is_err()
                && let Some(l) = parse_len(v, &ctx)
            {
                *v = format!("{}px", l.resolve(fs));
            }
        }
        if let Some(w) = own.get_mut("font-weight") {
            *w = font_weight(w, parent.map_or(400, |p| p.font_weight)).to_string();
        }
        if own.get("color").is_some_and(|c| c.eq_ignore_ascii_case("currentcolor")) {
            own.remove("color");
        }

        let out_of_flow = own.get("position").is_some_and(|p| p == "absolute" || p == "fixed");
        let mut container = dom.parent(n).filter(|&p| dom.is_element(p));
        let item = parent.is_some_and(|p| {
            matches!(p.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid)
        });
        if (item || out_of_flow || parent.is_none())
            && let Some(d) = own.get_mut("display")
        {
            let block = match d.as_str() {
                "inline" | "inline-block" => Some("block"),
                "inline-flex" => Some("flex"),
                "inline-grid" => Some("grid"),
                _ => None,
            };
            if let Some(b) = block {
                *d = b.to_string();
            }
        }

        let atomic = own.get("display").is_some_and(|d| d.starts_with("inline-"));
        if let Some(p) = parent
            && !atomic
            && !out_of_flow
            && p.text_decoration != "none"
            && own.get("text-decoration-line").is_none_or(|l| l == "none")
        {
            own.remove("text-decoration");
            for k in ["text-decoration-line", "text-decoration-style", "text-decoration-thickness"] {
                if let Some(v) = p.raw.get(k) {
                    own.insert(k.to_string(), v.clone());
                }
            }
            let color = p.raw.get("text-decoration-color").filter(|c| !c.eq_ignore_ascii_case("currentcolor"));
            if let Some(c) = color.or_else(|| p.raw.get("color")) {
                own.insert("text-decoration-color".into(), c.clone());
            }
        }

        if let Some(areas) = parent.and_then(|p| p.raw.get("grid-template-areas")) {
            for (key, slot) in
                [("grid-row-start", 0), ("grid-row-end", 1), ("grid-column-start", 2), ("grid-column-end", 3)]
            {
                if let Some(line) = own.get(key).filter(|l| is_area_name(l)).and_then(|l| area_lines(areas, l))
                    && let Some(v) = line.get(slot).map(usize::to_string)
                {
                    own.insert(key.to_string(), v);
                }
            }
        }
        if own.get("grid-template-columns").is_some_and(|v| v.contains("auto-fi")) {
            let mut avail = self.viewport.0;
            while let Some(p) = container {
                if let Some(w) = self.widths.get(p).filter(|w| **w > 0.0) {
                    avail = *w;
                    break;
                }
                container = dom.parent(p);
            }
            let avail = content_width(&typed(own.clone(), self.viewport), avail);
            let gap = own.get("column-gap").and_then(|g| parse_len(g, &ctx)).map_or(0.0, |g| g.resolve(avail));
            let children = dom.child_elements(n).len();
            if let Some(v) = own.get_mut("grid-template-columns") {
                *v = resolve_auto_repeat(v, avail, gap, children, &ctx);
                own.remove("grid-template");
                own.remove("grid");
            }
        }
    }

    fn record_width(&mut self, n: NodeId, style: &ComputedStyle) {
        let outer = self.dom.parent(n).and_then(|p| self.widths.get(p)).copied().filter(|w| *w > 0.0);
        let width = content_width(style, outer.unwrap_or(self.viewport.0));
        if let Some(w) = self.widths.get_mut(n) {
            *w = width;
        }
    }
}

/// Content width of a box assumed to fill `outer` unless sized explicitly.
fn content_width(s: &ComputedStyle, outer: f64) -> f64 {
    let len = |d: Dim| if let Dim::Len(l) = d { Some(l.resolve(outer)) } else { None };
    let edges = s.padding[1].resolve(outer) + s.padding[3].resolve(outer) + s.border_width[1] + s.border_width[3];
    let absolute = matches!(s.position, Position::Absolute | Position::Fixed);
    let insets = if absolute { &s.inset } else { &s.margin };
    let fill = outer - len(insets[1]).unwrap_or(0.0) - len(insets[3]).unwrap_or(0.0);
    let content = |w: f64| if s.border_box { w - edges } else { w };
    let width = len(s.width).map_or(fill - edges, content);
    len(s.max_width).map_or(width, |m| width.min(content(m))).max(0.0)
}

/// `root_vars` are injected at `:root` with the lowest priority (`--accent` -> value; names include `--`).
pub fn cascade(
    dom: &Dom,
    sheets: &[Stylesheet],
    root_vars: &BTreeMap<String, String>,
    viewport: (f64, f64),
) -> StyleMap {
    let order = dom.descendants(0);
    let pseudos: Vec<NodeId> = order.iter().copied().filter(|&n| dom.has_attr(n, "data-hf-pseudo")).collect();
    let stripped = (!pseudos.is_empty()).then(|| {
        let mut d = dom.clone();
        pseudos.iter().for_each(|&n| d.detach(n));
        d
    });
    let mut cascade = Cascade {
        dom,
        matching_dom: stripped.as_ref().unwrap_or(dom),
        index: RuleIndex::new(sheets, None),
        root_vars,
        viewport,
        root_font_size: 16.0,
        widths: vec![0.0; dom.nodes.len()],
    };
    let mut styles: Vec<Option<ComputedStyle>> = vec![None; dom.nodes.len()];
    for n in order.into_iter().filter(|&n| dom.is_element(n)) {
        let parent = dom.parent(n).and_then(|p| styles.get(p)).and_then(Option::as_ref);
        let style = cascade.node(n, parent);
        if let Some(slot) = styles.get_mut(n) {
            *slot = Some(style);
        }
    }
    StyleMap { styles }
}

// ---------------------------------------------------------------------------------------------
// Pseudo-elements
// ---------------------------------------------------------------------------------------------

fn unescape_css(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 && let Some(h) = chars.next_if(char::is_ascii_hexdigit) {
            hex.push(h);
        }
        if hex.is_empty() {
            // An escaped newline continues the string.
            out.extend(chars.next().filter(|c| *c != '\n'));
        } else {
            chars.next_if(|c| c.is_whitespace());
            out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
        }
    }
    out
}

/// Text of a `content` value; `None` when no box is generated. Counters and images contribute nothing.
fn content_text(dom: &Dom, n: NodeId, value: &str) -> Option<String> {
    let mut out = String::new();
    for t in split_top_level(value, ' ') {
        let lower = t.to_ascii_lowercase();
        if t.starts_with(['"', '\'']) {
            let inner = t.get(1..t.len().saturating_sub(1).max(1)).unwrap_or("");
            out.push_str(&unescape_css(inner));
        } else if let Some(name) = lower.strip_prefix("attr(").and_then(|a| a.strip_suffix(')')) {
            let name = name.split([',', ' ']).next().unwrap_or("");
            out.push_str(dom.attr(n, name).unwrap_or(""));
        } else {
            match lower.as_str() {
                "none" | "normal" | "initial" | "unset" | "inherit" | "revert" => return None,
                "open-quote" => out.push('\u{201c}'),
                "close-quote" => out.push('\u{201d}'),
                // Alternative text follows.
                "/" => break,
                _ => {}
            }
        }
    }
    Some(out)
}

/// Materialises `::before` / `::after` with string `content` as synthesised `<span data-hf-pseudo="before|after">`
/// children carrying the rule's declarations as inline style. Call before [`cascade`].
pub fn materialize_pseudo_elements(dom: &mut Dom, sheets: &[Stylesheet]) {
    let mut found: Vec<(NodeId, &str, String, String)> = Vec::new();
    // Only needed when `content` itself uses `var()`.
    let mut styles: Option<StyleMap> = None;
    for which in ["before", "after"] {
        let index = RuleIndex::new(sheets, Some(which));
        if index.entries.is_empty() {
            continue;
        }
        for n in dom.descendants(0) {
            let excluded = matches!(
                dom.tag(n),
                "" | "img" | "video" | "canvas" | "iframe" | "input" | "textarea" | "select" | "br" | "hr" | "script"
                    | "style" | "template" | "head" | "title" | "meta" | "link" | "audio" | "source"
            );
            let done = |&c: &NodeId| dom.attr(c, "data-hf-pseudo") == Some(which);
            if excluded || dom.has_attr(n, "data-hf-pseudo") || dom.children(n).iter().any(done) {
                continue;
            }
            let matched = index.matching(dom, n);
            let decls = ordered(&matched, &[]);
            let Some(content) = decls.iter().rev().find(|d| d.name == "content") else { continue };
            let value = if find_var(&content.value).is_some() {
                let map = styles.get_or_insert_with(|| cascade(dom, sheets, &BTreeMap::new(), (1920.0, 1080.0)));
                let own = decls.iter().map(|d| (d.name.as_str(), d.value.as_str()));
                let vars = resolve_custom(own, map.get(n).map(|s| &s.raw));
                substitute(&content.value, 0, &mut |name, _| vars.get(name).cloned())
            } else {
                Some(content.value.clone())
            };
            let Some(text) = value.and_then(|v| content_text(dom, n, &v)) else { continue };
            let style: Vec<String> = decls
                .iter()
                .filter(|d| d.name != "content")
                .map(|d| format!("{}: {}{}", d.name, d.value, if d.important { " !important" } else { "" }))
                .collect();
            found.push((n, which, text, style.join("; ")));
        }
    }
    for (n, which, text, style) in found {
        let span = dom.create_element("span");
        dom.set_attr(span, "data-hf-pseudo", which);
        dom.set_attr(span, "style", &style);
        if !text.is_empty() {
            let text = dom.create_text(&text);
            dom.append_child(span, text);
        }
        let before = if which == "before" { dom.children(n).first().copied() } else { None };
        dom.insert_before(n, span, before);
    }
}

// ---------------------------------------------------------------------------------------------
// Typing
// ---------------------------------------------------------------------------------------------

fn display(v: &str) -> Option<Display> {
    Some(match v.to_ascii_lowercase().as_str() {
        "none" => Display::None,
        "block" | "flow-root" | "list-item" | "table" | "table-row-group" | "table-header-group"
        | "table-footer-group" | "table-caption" | "table-cell" | "-webkit-box" => Display::Block,
        "inline" => Display::Inline,
        "inline-block" | "inline-table" | "-webkit-inline-box" => Display::InlineBlock,
        // Rows share their width between cells, see `typed`.
        "flex" | "-webkit-flex" | "table-row" => Display::Flex,
        "inline-flex" | "-webkit-inline-flex" => Display::InlineFlex,
        "grid" => Display::Grid,
        "inline-grid" => Display::InlineGrid,
        "contents" => Display::Contents,
        _ => return None,
    })
}

fn number_or_pct(v: &str) -> Option<f64> {
    let v = v.trim();
    let n = match v.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().ok()? / 100.0,
        None => v.parse::<f64>().ok()?,
    };
    n.is_finite().then_some(n)
}

fn align(v: &str) -> Align {
    // `safe center`, `last baseline`: the position is the last word.
    match v.split_whitespace().last().unwrap_or("").to_ascii_lowercase().as_str() {
        "start" | "flex-start" | "self-start" | "left" => Align::Start,
        "end" | "flex-end" | "self-end" | "right" => Align::End,
        "center" => Align::Center,
        "stretch" => Align::Stretch,
        "baseline" => Align::Baseline,
        "space-between" => Align::SpaceBetween,
        "space-around" => Align::SpaceAround,
        "space-evenly" => Align::SpaceEvenly,
        _ => Align::Normal,
    }
}

fn track(token: &str, ctx: &UnitCtx) -> TrackSize {
    let t = token.trim().to_ascii_lowercase();
    let fr = |s: &str| s.trim().strip_suffix("fr").and_then(|n| n.trim().parse::<f64>().ok()).filter(|n| n.is_finite());
    if let Some(args) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let args = split_top_level(args, ',');
        let min = args.first().and_then(|a| parse_len(a, ctx));
        let max = args.get(1).map_or("auto", String::as_str);
        return match (min, fr(max), parse_len(max, ctx)) {
            (Some(min), Some(f), _) => TrackSize::MinMaxFr(min, f),
            (Some(min), _, Some(max)) => TrackSize::MinMaxLen(min, max),
            _ => track(max, ctx),
        };
    }
    match t.as_str() {
        "min-content" => TrackSize::MinContent,
        "max-content" => TrackSize::MaxContent,
        _ => fr(&t).map(TrackSize::Fr).or_else(|| parse_len(&t, ctx).map(TrackSize::Len)).unwrap_or(TrackSize::Auto),
    }
}

/// Track list with `repeat()` expanded; `[line-name]`s are dropped.
fn parse_tracks(value: &str, ctx: &UnitCtx) -> Vec<TrackSize> {
    let mut out = Vec::new();
    if matches!(value.trim(), "none" | "subgrid" | "masonry") {
        return out;
    }
    for token in split_top_level(value, ' ').iter().filter(|t| !t.starts_with('[')) {
        let lower = token.to_ascii_lowercase();
        match lower.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')).and_then(|r| r.split_once(',')) {
            Some((count, list)) => {
                let unit: Vec<TrackSize> = split_top_level(list, ' ')
                    .iter()
                    .filter(|t| !t.starts_with('['))
                    .map(|t| track(t, ctx))
                    .collect();
                for _ in 0..count.trim().parse::<usize>().unwrap_or(1).min(MAX_TRACKS) {
                    out.extend_from_slice(&unit);
                    if out.len() >= MAX_TRACKS {
                        break;
                    }
                }
            }
            None => out.push(track(token, ctx)),
        }
    }
    out.truncate(MAX_TRACKS);
    out
}

fn placement(start: Option<&str>, end: Option<&str>) -> GridPlacement {
    let mut out = GridPlacement::default();
    for (i, v) in [start, end].into_iter().enumerate() {
        let Some(v) = v else { continue };
        if let Some(n) = v.trim().strip_prefix("span") {
            out.span = n.trim().parse::<u32>().unwrap_or(1).clamp(1, MAX_TRACKS as u32);
        } else if let Ok(line) = v.trim().parse::<i32>() {
            let line = line.clamp(-(MAX_TRACKS as i32), MAX_TRACKS as i32);
            if i == 0 { out.start = line } else { out.end = line }
        }
    }
    out
}

fn background_layers(get: Get<'_, '_>, ctx: &UnitCtx) -> Vec<BgLayer> {
    let list = |name: &str| split_top_level(get(name).unwrap_or(""), ',');
    let (sizes, positions, repeats) = (list("background-size"), list("background-position"), list("background-repeat"));
    // Shorter lists repeat to match the number of images.
    let nth = |l: &[String], i: usize| l.get(i.checked_rem(l.len()).unwrap_or(0)).cloned();
    list("background-image")
        .iter()
        .enumerate()
        .filter_map(|(i, image)| {
            Some(BgLayer {
                image: parse_bg_image(image, ctx)?,
                size: nth(&sizes, i).unwrap_or_else(|| "auto".to_string()),
                position: nth(&positions, i)
                    .and_then(|p| parse_position(&split_top_level(&p, ' '), ctx))
                    .unwrap_or([LenPct::ZERO; 2]),
                repeat: nth(&repeats, i).is_none_or(|r| !r.contains("no-repeat")),
            })
        })
        .collect()
}

fn animations(get: Get<'_, '_>) -> Vec<CssAnimation> {
    let lists = ANIMATION.map(|name| split_top_level(get(name).unwrap_or(""), ','));
    let [names, ..] = &lists;
    (0..names.len())
        .filter_map(|i| {
            let nth = |slot: usize, default: &str| {
                let l = lists.get(slot).map_or(&[][..], Vec::as_slice);
                l.get(i.checked_rem(l.len()).unwrap_or(0)).map_or(default, String::as_str).to_string()
            };
            let name = nth(0, "none").trim_matches(['"', '\'']).to_string();
            let count = nth(4, "1");
            (name != "none" && !name.is_empty()).then(|| CssAnimation {
                name,
                duration: parse_time(&nth(1, "0s")).unwrap_or(0.0).max(0.0),
                delay: parse_time(&nth(2, "0s")).unwrap_or(0.0),
                iterations: if count == "infinite" {
                    f64::INFINITY
                } else {
                    count.parse::<f64>().ok().filter(|c| *c >= 0.0).unwrap_or(1.0)
                },
                direction: nth(5, "normal"),
                fill: nth(6, "none"),
                timing: nth(3, "ease"),
                paused: nth(7, "running") == "paused",
            })
        })
        .collect()
}

/// `translate`, `rotate`, `scale` apply before `transform`, in that order.
fn transform_list(get: Get<'_, '_>) -> String {
    let mut out = Vec::new();
    let own = |name: &str| get(name).filter(|v| *v != "none").map(|v| split_top_level(v, ' '));
    if let Some(t) = own("translate") {
        out.push(format!("{}({})", if t.len() > 2 { "translate3d" } else { "translate" }, t.join(", ")));
    }
    if let Some(t) = own("rotate") {
        let axis = |x: &str| t.iter().any(|v| v.eq_ignore_ascii_case(x));
        let angle = t.iter().find(|v| v.ends_with(|c: char| c.is_ascii_alphabetic()) && parse_angle(v).is_some());
        let f = match t.as_slice() {
            [x, y, z, _] => format!("rotate3d({x}, {y}, {z}, "),
            _ if axis("x") => "rotateX(".to_string(),
            _ if axis("y") => "rotateY(".to_string(),
            _ => "rotate(".to_string(),
        };
        out.extend(angle.map(|a| format!("{f}{a})")));
    }
    if let Some(t) = own("scale") {
        let n: Vec<String> = t.iter().take(2).filter_map(|v| number_or_pct(v)).map(|v| v.to_string()).collect();
        if !n.is_empty() {
            out.push(format!("scale({})", n.join(", ")));
        }
    }
    out.extend(get("transform").filter(|v| *v != "none").map(str::to_string));
    out.join(" ")
}

/// Builds the typed style from an already cascaded, `var()`-free raw map whose `font-size` is absolute px.
/// Used by [`cascade`] itself and by the compiler to re-type `HfElementStyle::css_raw`.
///
/// A shorthand only supplies longhands that are absent from `raw`.
pub fn computed_from_raw(raw: &BTreeMap<String, String>, viewport: (f64, f64)) -> ComputedStyle {
    typed(raw.clone(), viewport)
}

fn typed(raw: Raw, viewport: (f64, f64)) -> ComputedStyle {
    let mut filled: BTreeMap<&str, String> = BTreeMap::new();
    // Narrower shorthands come later in the table (`border` before `border-top`), so they overwrite.
    for (name, list) in SHORTHANDS {
        if let Some(value) = raw.get(*name)
            && list.iter().any(|l| !raw.contains_key(*l))
            && let Some(values) = expand(name, value)
        {
            filled.extend(list.iter().copied().zip(values).filter(|(l, _)| !raw.contains_key(*l)));
        }
    }
    let lookup = |name: &str| raw.get(name).or_else(|| filled.get(name)).map(|v| v.trim());
    let get: Get = &lookup;
    let word = |name: &str| get(name).unwrap_or("").to_ascii_lowercase();
    let base = ComputedStyle::default();

    let mut ctx = UnitCtx { viewport, ..UnitCtx::default() };
    let font_size = get("font-size").map_or(16.0, |v| font_size_px(v, 16.0, &ctx));
    ctx.font_size = font_size;
    if let Some(c) = get("color").and_then(parse_color) {
        ctx.current_color = c;
    }
    let color = |name: &str| -> Option<Rgba> {
        let v = word(name);
        if v == "currentcolor" {
            Some(ctx.current_color)
        } else if v.contains("currentcolor") {
            parse_color(&v.replace("currentcolor", &super::color::format_color(ctx.current_color)))
        } else {
            parse_color(&v)
        }
    };
    let len = |name: &str| get(name).and_then(|v| parse_len(v, &ctx));
    let dim = |name: &str, default: Dim| get(name).and_then(|v| parse_dim(v, &ctx)).unwrap_or(default);
    let zero = Dim::Len(LenPct::ZERO);
    let line_width = |name: &str| match word(name).as_str() {
        "thin" => 1.0,
        "medium" | "" => 3.0,
        "thick" => 5.0,
        v => parse_len(v, &ctx).map_or(0.0, |l| l.px.max(0.0)),
    };
    let number = |name: &str| get(name).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let origin = |name: &str| {
        let tokens = split_top_level(get(name).unwrap_or(""), ' ');
        parse_position(tokens.get(..tokens.len().min(2)).unwrap_or(&[]), &ctx).unwrap_or([LenPct::pct(0.5); 2])
    };
    let clips = |v: &str| matches!(v, "hidden" | "clip" | "auto" | "scroll");

    let border_style = [0, 1, 2, 3].map(|i| {
        let s = word(BORDER[4 + i]);
        if s.is_empty() { "none".to_string() } else { s }
    });
    let border_width = [0, 1, 2, 3].map(|i: usize| {
        if matches!(border_style[i].as_str(), "none" | "hidden") { 0.0 } else { line_width(BORDER[i]) }
    });
    let cell = word("display") == "table-cell";
    let stroke = if get("-webkit-text-stroke-width").is_some() { line_width("-webkit-text-stroke-width") } else { 0.0 };
    let ratio = get("aspect-ratio").and_then(|v| {
        let v = v.replace("auto", "");
        let (w, h) = v.split_once('/').unwrap_or((&v, "1"));
        let r = w.trim().parse::<f64>().ok()? / h.trim().parse::<f64>().ok()?;
        (r.is_finite() && r > 0.0).then_some(r)
    });
    let auto_track =
        |name: &str| parse_tracks(get(name).unwrap_or(""), &ctx).first().copied().unwrap_or(TrackSize::Auto);

    ComputedStyle {
        display: display(&word("display")).unwrap_or(Display::Inline),
        position: match word("position").as_str() {
            "relative" => Position::Relative,
            "absolute" => Position::Absolute,
            "fixed" => Position::Fixed,
            "sticky" => Position::Sticky,
            _ => Position::Static,
        },
        inset: INSET.map(|n| dim(n, Dim::Auto)),
        width: dim("width", Dim::Auto),
        height: dim("height", Dim::Auto),
        min_width: dim("min-width", Dim::Auto),
        min_height: dim("min-height", Dim::Auto),
        max_width: dim("max-width", Dim::Auto),
        max_height: dim("max-height", Dim::Auto),
        aspect_ratio: ratio,
        border_box: word("box-sizing") == "border-box",
        margin: MARGIN.map(|n| dim(n, zero)),
        padding: PADDING.map(|n| len(n).unwrap_or_default()),
        border_width,
        border_color: [0, 1, 2, 3].map(|i| color(BORDER[8 + i]).unwrap_or(ctx.current_color)),
        border_style,
        border_radius: RADII.map(|n| {
            let radii = split_top_level(get(n).unwrap_or(""), ' ');
            radii.first().and_then(|v| parse_len(v, &ctx)).unwrap_or_default()
        }),
        outline_width: {
            let ostyle = word("outline-style");
            if matches!(ostyle.as_str(), "" | "none" | "hidden") {
                0.0
            } else {
                match word("outline-width").as_str() {
                    "thin" => 1.0,
                    "medium" | "" => 3.0,
                    "thick" => 5.0,
                    w => parse_len(w, &ctx).map_or(0.0, |l| l.px.max(0.0)),
                }
            }
        },
        outline_color: color("outline-color").unwrap_or(ctx.current_color),
        outline_style: word("outline-style"),
        outline_offset: len("outline-offset").map_or(0.0, |l| l.px),
        flex_direction: match word("flex-direction").as_str() {
            "row-reverse" => FlexDirection::RowReverse,
            "column" => FlexDirection::Column,
            "column-reverse" => FlexDirection::ColumnReverse,
            _ => FlexDirection::Row,
        },
        flex_wrap: match word("flex-wrap").as_str() {
            "wrap" => FlexWrap::Wrap,
            "wrap-reverse" => FlexWrap::WrapReverse,
            _ => FlexWrap::NoWrap,
        },
        flex_grow: number("flex-grow").unwrap_or(if cell { 1.0 } else { 0.0 }).max(0.0),
        flex_shrink: number("flex-shrink").unwrap_or(1.0).max(0.0),
        flex_basis: dim("flex-basis", if cell && get("width").is_none() { zero } else { Dim::Auto }),
        order: number("order").map_or(0, |v| v as i32),
        gap: ["row-gap", "column-gap"].map(|n| len(n).unwrap_or_default()),
        justify_content: align(&word("justify-content")),
        align_items: align(&word("align-items")),
        align_content: align(&word("align-content")),
        align_self: align(&word("align-self")),
        justify_items: align(&word("justify-items")),
        justify_self: align(&word("justify-self")),
        grid_columns: parse_tracks(get("grid-template-columns").unwrap_or("none"), &ctx),
        grid_rows: parse_tracks(get("grid-template-rows").unwrap_or("none"), &ctx),
        grid_auto_rows: auto_track("grid-auto-rows"),
        grid_auto_columns: auto_track("grid-auto-columns"),
        grid_flow_column: word("grid-auto-flow").contains("column"),
        grid_column: placement(get("grid-column-start"), get("grid-column-end")),
        grid_row: placement(get("grid-row-start"), get("grid-row-end")),
        object_fit: match word("object-fit").as_str() {
            "contain" => ObjectFit::Contain,
            "cover" => ObjectFit::Cover,
            "none" => ObjectFit::None,
            "scale-down" => ObjectFit::ScaleDown,
            _ => ObjectFit::Fill,
        },
        object_position: origin("object-position"),
        overflow_hidden: clips(&word("overflow-x")) || clips(&word("overflow-y")),
        z_index: get("z-index").and_then(|v| v.parse::<i32>().ok()),
        opacity: get("opacity").and_then(number_or_pct).unwrap_or(1.0).clamp(0.0, 1.0),
        visible: !matches!(word("visibility").as_str(), "hidden" | "collapse"),
        font_family: get("font-family").map_or(base.font_family, str::to_string),
        font_size,
        font_weight: get("font-weight").map_or(400, |v| font_weight(v, 400)),
        italic: matches!(word("font-style").split(' ').next(), Some("italic" | "oblique")),
        line_height: match get("line-height") {
            Some(v) => match v.parse::<f64>() {
                Ok(n) if n.is_finite() => n * font_size,
                _ => parse_len(v, &ctx).map_or(1.2 * font_size, |l| l.resolve(font_size)),
            },
            None => 1.2 * font_size,
        },
        letter_spacing: len("letter-spacing").map_or(0.0, |l| l.resolve(font_size)),
        word_spacing: len("word-spacing").map_or(0.0, |l| l.resolve(font_size)),
        float_right: matches!(word("float").as_str(), "right" | "inline-end"),
        text_align: match word("text-align").as_str() {
            "center" | "-webkit-center" => TextAlignCss::Center,
            "right" | "end" => TextAlignCss::Right,
            "justify" => TextAlignCss::Justify,
            _ => TextAlignCss::Left,
        },
        text_transform: match word("text-transform").as_str() {
            "uppercase" => TextTransform::Uppercase,
            "lowercase" => TextTransform::Lowercase,
            "capitalize" => TextTransform::Capitalize,
            _ => TextTransform::None,
        },
        white_space: match word("white-space").as_str() {
            "nowrap" => WhiteSpace::NoWrap,
            "pre" => WhiteSpace::Pre,
            "pre-wrap" | "break-spaces" => WhiteSpace::PreWrap,
            "pre-line" => WhiteSpace::PreLine,
            _ if word("text-wrap") == "nowrap" => WhiteSpace::NoWrap,
            _ => WhiteSpace::Normal,
        },
        text_decoration: get("text-decoration-line").unwrap_or("none").to_ascii_lowercase(),
        text_stroke: (stroke > 0.0)
            .then(|| (stroke, color("-webkit-text-stroke-color").unwrap_or(ctx.current_color))),
        color: color("-webkit-text-fill-color").unwrap_or(ctx.current_color),
        background_clip_text: word("background-clip").contains("text"),
        background_color: color("background-color").unwrap_or([0.0; 4]),
        background_layers: background_layers(get, &ctx),
        box_shadow: get("box-shadow").map_or_else(Vec::new, |v| parse_shadows(v, &ctx)),
        text_shadow: get("text-shadow").map_or_else(Vec::new, |v| parse_shadows(v, &ctx)),
        filter: get("filter").map_or_else(Vec::new, |v| parse_filters(v, &ctx)),
        backdrop_filter: get("backdrop-filter").map_or_else(Vec::new, |v| parse_filters(v, &ctx)),
        clip_path: get("clip-path").filter(|v| *v != "none").map(str::to_string),
        mask_image: ["mask-image", "-webkit-mask-image", "mask", "-webkit-mask"]
            .into_iter()
            .find_map(|k| {
                let raw_val = get(k)?.trim();
                if raw_val.is_empty() || raw_val.eq_ignore_ascii_case("none") {
                    return None;
                }
                for tok in split_top_level(raw_val, ' ') {
                    if let Some(img) = parse_bg_image(&tok, &ctx) {
                        return Some(img);
                    }
                }
                parse_bg_image(raw_val, &ctx)
            }),
        transform: parse_transform(&transform_list(get), &ctx),
        transform_origin: origin("transform-origin"),
        mix_blend_mode: get("mix-blend-mode").unwrap_or("normal").to_ascii_lowercase(),
        animations: animations(get),
        raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: (f64, f64) = (1920.0, 1080.0);

    fn styles(html: &str) -> (Dom, StyleMap) {
        let mut dom = Dom::parse(html);
        let sheets = collect_stylesheets(&dom, VIEWPORT);
        materialize_pseudo_elements(&mut dom, &sheets);
        let map = cascade(&dom, &sheets, &BTreeMap::new(), VIEWPORT);
        (dom, map)
    }

    fn style_of(html: &str, id: &str) -> ComputedStyle {
        let (dom, map) = styles(html);
        map.get(dom.element_by_id(id).unwrap()).unwrap().clone()
    }

    fn px(v: f64) -> Dim {
        Dim::Len(LenPct::px(v))
    }

    #[test]
    fn cascade_order() {
        let s = style_of(
            "<style>#a{width:1px;height:1px!important;top:1px} .c{width:2px;height:2px;top:2px!important}
             div{left:5px} .c{left:6px} .c{left:7px} div{left:8px; right: 1px; right: bogus}</style>
             <div id=a class='c c' style='width:3px;height:3px;top:3px'></div>",
            "a",
        );
        assert_eq!((s.width, s.height), (px(3.0), px(1.0)));
        assert_eq!((s.inset[0], s.inset[3], s.inset[1]), (px(2.0), px(7.0), px(1.0)));
    }

    #[test]
    fn variables() {
        let s = style_of(
            "<style>:root{--x:10px;--a:var(--b,1px);--b:var(--a)} #p{--y:calc(var(--x) * 2)}
             #a{width:var(--y);height:var(--none, var(--nope, 7px));left:var(--a, 4px);top:3px;top:var(--none)}</style>
             <div id=p><div id=a></div></div>",
            "a",
        );
        assert_eq!((s.width, s.height), (px(20.0), px(7.0)));
        assert_eq!((s.inset[3], s.inset[0]), (px(4.0), Dim::Auto));
        let dom = Dom::parse("<div id=a style='color:var(--c)'></div>");
        let vars = BTreeMap::from([("--c".to_string(), "#ff0000".to_string())]);
        let map = cascade(&dom, &[], &vars, VIEWPORT);
        assert_eq!(map.get(dom.element_by_id("a").unwrap()).unwrap().color, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn exponential_variables_are_bounded() {
        let mut css = String::from("--v0: aaaaaaaaaa;");
        for i in 1..200 {
            css.push_str(&format!("--v{i}: var(--v{0}) var(--v{0});", i - 1));
        }
        assert_eq!(style_of(&format!("<div id=a style='{css} width: var(--v199)'></div>"), "a").width, Dim::Auto);
    }

    #[test]
    fn font_relative_inheritance() {
        let s = style_of(
            "<style>html{font-size:10px} #p{font-size:2em;letter-spacing:.1em;line-height:150%}
             #a{font-size:clamp(1rem, 200%, 3rem);padding:1em 1rem;font-weight:bold}</style>
             <html><body><div id=p><b><span id=a></span></b></div></body></html>",
            "a",
        );
        assert_eq!((s.font_size, s.letter_spacing, s.line_height), (30.0, 2.0, 30.0));
        assert_eq!((s.padding[0], s.padding[1]), (LenPct::px(30.0), LenPct::px(10.0)));
        assert_eq!(s.raw.get("font-size").map(String::as_str), Some("30px"));
        assert_eq!(s.font_weight, 700);
    }

    #[test]
    fn shorthands_follow_cascade_order() {
        let s = style_of(
            "<div id=a style=\"margin-left:9px;margin:1px 2px;margin-top:5px;border:2px solid;border-top:none;
             color:#00ff00;font:italic 600 20px/1.5 'A B', serif;border-radius:4px 8px;
             background:url(a/b.png) center/cover no-repeat, linear-gradient(red, blue) #0000ff;
             animation:spin 2s linear .5s infinite both;inset-inline:3px;gap:1px 2px\"></div>",
            "a",
        );
        assert_eq!(s.margin, [px(5.0), px(2.0), px(1.0), px(2.0)]);
        assert!(!s.raw.contains_key("margin"));
        assert_eq!(s.border_width, [0.0, 2.0, 2.0, 2.0]);
        assert_eq!(s.border_color[1], [0.0, 1.0, 0.0, 1.0]);
        assert_eq!((s.italic, s.font_weight, s.line_height), (true, 600, 30.0));
        assert_eq!(s.font_family, "'A B', serif");
        assert_eq!(s.border_radius[3], LenPct::px(8.0));
        assert_eq!(s.background_layers.len(), 2);
        assert_eq!((s.background_layers[0].size.as_str(), s.background_layers[0].repeat), ("cover", false));
        assert_eq!(s.background_color, [0.0, 0.0, 1.0, 1.0]);
        let a = &s.animations[0];
        assert_eq!((a.name.as_str(), a.duration, a.delay, a.fill.as_str()), ("spin", 2.0, 0.5, "both"));
        assert!(a.iterations.is_infinite());
        assert_eq!((s.inset[1], s.gap), (px(3.0), [LenPct::px(1.0), LenPct::px(2.0)]));
    }

    #[test]
    fn pseudo_elements() {
        let (dom, map) = styles(
            "<style>#a::before{content:'\\201C' attr(title);color:#ff0000} #a::after{content:'';position:absolute}
             *::after{box-sizing:border-box} #b:first-child{width:4px} span{width:99px}</style>
             <div id=a title=T><i id=b></i></div>",
        );
        let kids = dom.child_elements(dom.element_by_id("a").unwrap());
        assert_eq!(kids.len(), 3);
        assert_eq!(dom.text_content(kids[0]), "\u{201c}T");
        let before = map.get(kids[0]).unwrap();
        assert_eq!((before.color, before.width), ([1.0, 0.0, 0.0, 1.0], Dim::Auto));
        assert_eq!(map.get(kids[1]).unwrap().width, px(4.0));
        let after = map.get(kids[2]).unwrap();
        assert_eq!((after.position, after.display), (Position::Absolute, Display::Block));
    }

    #[test]
    fn flex_and_grid() {
        let html = "<style>#g{display:grid;width:1000px;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:20px}
             #h{display:grid;grid-template:'a a' 40px 'b c' 1fr / 100px repeat(2, 1fr)} #c{grid-area:b}
             #d{grid-column:2 / span 3} #f{flex:1;place-content:center space-between}</style>
             <div id=g><p></p><p></p><p></p><p></p></div>
             <div id=h><span id=c></span><div id=d></div></div><div id=f></div>";
        assert_eq!(style_of(html, "g").grid_columns, vec![TrackSize::MinMaxFr(LenPct::px(300.0), 1.0); 3]);
        let h = style_of(html, "h");
        assert_eq!(h.grid_rows, vec![TrackSize::Len(LenPct::px(40.0)), TrackSize::Fr(1.0)]);
        assert_eq!(h.grid_columns.len(), 3);
        let c = style_of(html, "c");
        assert_eq!(c.display, Display::Block);
        assert_eq!((c.grid_row.start, c.grid_row.end, c.grid_column.start, c.grid_column.end), (2, 3, 1, 2));
        assert_eq!(style_of(html, "d").grid_column, GridPlacement { start: 2, end: 0, span: 3 });
        let f = style_of(html, "f");
        assert_eq!((f.flex_grow, f.flex_basis), (1.0, Dim::Len(LenPct::pct(0.0))));
        assert_eq!((f.align_content, f.justify_content), (Align::Center, Align::SpaceBetween));
    }

    #[test]
    fn raw_round_trip() {
        let (_, map) = styles(
            "<style>html{font-size:20px} body{font:1.2rem/1.4 Inter;color:#123456} h1{letter-spacing:-.02em}
             .t{background:linear-gradient(90deg,red,blue);-webkit-background-clip:text;-webkit-text-fill-color:transparent;
             translate:10px 20px;rotate:15deg;scale:1.5;transform:translateX(-50%);text-shadow:0 .1em 1rem currentColor}
             </style><html><body><h1>x <em class=t>y</em></h1><button>k</button><a href=x>l<b>m</b></a></body></html>",
        );
        for s in map.styles.iter().flatten() {
            assert_eq!(&computed_from_raw(&s.raw, VIEWPORT), s);
        }
        let t = map.styles.iter().flatten().find(|s| s.background_clip_text).unwrap();
        assert_eq!((t.color[3], t.italic, t.transform.rotation.round()), (0.0, true, 15.0));
    }

    #[test]
    fn svg_font_size_attribute_resolves_em_letter_spacing() {
        let s = style_of(
            r#"<svg width="400" height="200"><text id="t" font-family="Helvetica" font-size="200" style="letter-spacing:-0.05em">Hi</text></svg>"#,
            "t",
        );
        assert!((s.font_size - 200.0).abs() < 0.01, "font_size={}", s.font_size);
        assert!((s.letter_spacing - (-10.0)).abs() < 0.01, "letter_spacing={}", s.letter_spacing);
    }
}
