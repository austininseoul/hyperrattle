//! HyperFrames HTML -> `CompositionDocument`: CSS cascade, layout and `data-*`.

use std::collections::{BTreeMap, BTreeSet};

use hyperframes_bridge::api::{
    BridgeError, CompositionDocument, DiagnosticSeverity, HfDiagnostic, HfEffectSpec, HfElement, HfElementKind,
    HfElementStyle, HfKeyframeSpec, HfRect,
};
use serde::de::DeserializeOwned;

use super::dom::{Dom, NodeKind, Span, parse_decls};

pub(super) type Css = BTreeMap<String, String>;
pub(super) const TIME_EPS: f64 = 1e-4;

/// `HfElement::html_span` is the UTF-8 byte range of the whole element in `raw_html`.
pub fn parse_html(html: &str) -> Result<CompositionDocument, BridgeError> {
    if html.trim().is_empty() {
        return Err(BridgeError::new("empty-html", "Input HTML is empty"));
    }
    let dom = Dom::parse(html);
    let cx = Context::new(&dom).ok_or_else(|| BridgeError::new("missing-root", "No element with data-composition-id"))?;
    Ok(cx.document())
}

pub fn lint_html(html: &str) -> Vec<HfDiagnostic> {
    match parse_html(html) {
        Ok(doc) => doc.diagnostics,
        Err(e) => vec![diag(DiagnosticSeverity::Error, &e.code, e.message, None, None, None)],
    }
}

pub(super) fn diag(
    severity: DiagnosticSeverity, code: &str, message: String, id: Option<&str>, attribute: Option<&str>, span: Option<Span>,
) -> HfDiagnostic {
    HfDiagnostic {
        severity, code: code.to_owned(), message, element_id: id.map(str::to_owned),
        attribute: attribute.map(str::to_owned), span,
    }
}

pub(super) fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    s.strip_suffix("px").unwrap_or(s).trim_end().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn seconds(s: &str) -> Option<f64> {
    number(s.trim().trim_end_matches('s'))
}

/// Splits outside parentheses and quotes, dropping empty parts.
pub(super) fn split_top(s: &str, sep: fn(char) -> bool) -> Vec<&str> {
    let (mut out, mut depth, mut start, mut quote) = (Vec::new(), 0usize, 0, None);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, c) if depth == 0 && sep(c) => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out.retain(|p| !p.is_empty());
    out
}

/// `(selector text, body span)` of every top-level rule; at-rules keep their `@` prelude.
pub(super) fn parse_rules(css: &str) -> Vec<(String, Span)> {
    let b = css.as_bytes();
    let (mut out, mut prelude, mut i, mut seg, mut depth, mut body) = (Vec::new(), String::new(), 0, 0, 0usize, 0);
    while i < b.len() {
        if css.as_bytes()[i..].starts_with(b"/*") {
            if depth == 0 {
                prelude.push_str(&css[seg..i]);
            }
            i = css[i + 2..].find("*/").map_or(b.len(), |e| i + e + 4);
            seg = i;
            continue;
        }
        match b[i] {
            b'{' => {
                if depth == 0 {
                    prelude.push_str(&css[seg..i]);
                    body = i + 1;
                }
                depth += 1;
            }
            b'}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    out.push((prelude.trim().to_owned(), (body, i)));
                    prelude.clear();
                    seg = i + 1;
                }
            }
            b';' | b'}' if depth == 0 => {
                prelude.clear();
                seg = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn compound_matches(dom: &Dom, n: usize, compound: &str) -> bool {
    let node = &dom.nodes[n];
    if node.kind != NodeKind::Element {
        return false;
    }
    let mut rest = compound;
    while let Some(first) = rest.chars().next() {
        if first == '[' {
            let Some(end) = rest.find(']') else { return false };
            let ok = match rest[1..end].split_once('=') {
                Some((k, v)) => node.value(k) == Some(v.trim_matches(['"', '\''])),
                None => node.attr(&rest[1..end]).is_some(),
            };
            if !ok {
                return false;
            }
            rest = &rest[end + 1..];
            continue;
        }
        let body = if matches!(first, '.' | '#' | ':') { &rest[1..] } else { rest };
        let end = body.find(['.', '#', '[', ':']).unwrap_or(body.len());
        let name = &body[..end];
        let ok = !name.is_empty()
            && match first {
                '.' => node.value("class").is_some_and(|v| v.split_ascii_whitespace().any(|c| c == name)),
                '#' => node.value("id") == Some(name),
                ':' => name == "root" && node.tag == "html",
                _ => name == "*" || name.eq_ignore_ascii_case(&node.tag),
            };
        if !ok {
            return false;
        }
        rest = &body[end..];
    }
    true
}

pub(super) fn selector_matches(dom: &Dom, n: usize, selector: &str) -> bool {
    let parts: Vec<&str> = selector.split_whitespace().filter(|p| *p != ">").collect();
    let Some((last, rest)) = parts.split_last() else { return false };
    if !compound_matches(dom, n, last) {
        return false;
    }
    let mut at = n;
    rest.iter().rev().all(|part| {
        while at != 0 {
            at = dom.nodes[at].parent;
            if compound_matches(dom, at, part) {
                return true;
            }
        }
        false
    })
}

fn specificity(s: &str) -> (usize, usize) {
    (s.matches('#').count(), s.matches(['.', '[', ':']).count() * 100 + s.split_whitespace().filter(|p| p.starts_with(char::is_alphabetic)).count())
}

fn apply_decl(css: &mut Css, name: &str, value: &str) {
    let mut set = |k: &str, v: &str| {
        css.insert(k.to_owned(), v.to_owned());
    };
    match name {
        "inset" => {
            let v = split_top(value, char::is_whitespace);
            let Some(&top) = v.first() else { return };
            let right = v.get(1).copied().unwrap_or(top);
            set("top", top);
            set("right", right);
            set("bottom", v.get(2).copied().unwrap_or(top));
            set("left", v.get(3).copied().unwrap_or(right));
        }
        "font" => {
            let parts = split_top(value, char::is_whitespace);
            let sized = |p: &&str| p.starts_with(|c: char| c.is_ascii_digit() || c == '.') && p.parse::<f64>().is_err();
            let Some(at) = parts.iter().position(sized) else { return };
            for p in &parts[..at] {
                match *p {
                    "italic" | "oblique" => set("font-style", p),
                    p if p.starts_with("bold") || p.parse::<u32>().is_ok() => set("font-weight", p),
                    _ => {}
                }
            }
            let (size, line) = parts[at].split_once('/').unwrap_or((parts[at], "normal"));
            set("font-size", size);
            set("line-height", line);
            set("font-family", &parts[at + 1..].join(" "));
        }
        _ => {
            set(name, value);
            if name == "background" {
                css.remove("background-color");
            }
        }
    }
}

fn resolve_vars(value: &str, env: &Css) -> String {
    let mut out = value.to_owned();
    for _ in 0..32 {
        let Some(at) = out.find("var(") else { break };
        let mut depth = 0usize;
        let end = out[at..].char_indices().find_map(|(i, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            (c == ')' && depth == 0).then_some(at + i)
        });
        let Some(end) = end else { break };
        let (name, fallback) = out[at + 4..end].split_once(',').unwrap_or((&out[at + 4..end], ""));
        let with = env.get(name.trim()).map_or(fallback.trim(), String::as_str).to_owned();
        out.replace_range(at..=end, &with);
        if out.len() > 1 << 16 {
            return String::new();
        }
    }
    out
}

/// `px + fraction * basis`; `scalar` marks a unitless number.
#[derive(Clone, Copy)]
struct Linear {
    px: f64,
    fraction: f64,
    scalar: bool,
}

/// Recursive descent over a length or `calc()` expression.
struct Calc<'a> {
    rest: &'a str,
    font: f64,
    comp: (f64, f64),
    depth: u8,
}

impl Calc<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        let hit = self.rest.strip_prefix(c);
        self.rest = hit.unwrap_or(self.rest);
        hit.is_some()
    }

    fn sum(&mut self) -> Option<Linear> {
        let mut a = self.product()?;
        loop {
            let sign = if self.eat('+') { 1.0 } else if self.eat('-') { -1.0 } else { return Some(a) };
            let b = self.product()?;
            a = Linear { px: a.px + sign * b.px, fraction: a.fraction + sign * b.fraction, scalar: a.scalar && b.scalar };
        }
    }

    fn product(&mut self) -> Option<Linear> {
        let mut a = self.atom()?;
        loop {
            let divide = if self.eat('*') { false } else if self.eat('/') { true } else { return Some(a) };
            let mut b = self.atom()?;
            if !divide && a.scalar {
                std::mem::swap(&mut a, &mut b);
            }
            if !b.scalar || (divide && b.px == 0.0) {
                return None;
            }
            let k = if divide { 1.0 / b.px } else { b.px };
            a = Linear { px: a.px * k, fraction: a.fraction * k, scalar: a.scalar };
        }
    }

    fn atom(&mut self) -> Option<Linear> {
        self.rest = self.rest.trim_start();
        let nested = self.rest.strip_prefix("calc(").or_else(|| self.rest.strip_prefix('('));
        if let Some(rest) = nested {
            // Bounded so that hostile nesting cannot exhaust the stack.
            self.depth = self.depth.checked_sub(1)?;
            self.rest = rest;
            let v = self.sum()?;
            self.depth += 1;
            return self.eat(')').then_some(v);
        }
        let sign = usize::from(self.rest.starts_with(['-', '+']));
        let digits = self.rest[sign..].find(|c: char| !(c.is_ascii_digit() || c == '.'));
        let at = digits.map_or(self.rest.len(), |i| i + sign);
        let v = self.rest[..at].parse::<f64>().ok()?;
        let tail = &self.rest[at..];
        let end = tail.find(|c: char| !(c.is_ascii_alphabetic() || c == '%')).unwrap_or(tail.len());
        self.rest = &tail[end..];
        let (px, fraction) = match &tail[..end] {
            "" | "px" => (v, 0.0),
            "%" => (0.0, v / 100.0),
            "em" => (v * self.font, 0.0),
            "rem" => (v * 16.0, 0.0),
            "vw" => (v / 100.0 * self.comp.0, 0.0),
            "vh" => (v / 100.0 * self.comp.1, 0.0),
            _ => return None,
        };
        Some(Linear { px, fraction, scalar: end == 0 })
    }
}

fn linear(s: &str, font: f64, comp: (f64, f64)) -> Option<Linear> {
    let mut calc = Calc { rest: s.trim(), font, comp, depth: 32 };
    let v = calc.sum()?;
    (calc.rest.trim().is_empty() && v.px.is_finite() && v.fraction.is_finite()).then_some(v)
}

fn length(s: &str, basis: f64, font: f64, comp: (f64, f64)) -> Option<f64> {
    linear(s, font, comp).map(|v| v.px + v.fraction * basis)
}

/// `matrix(a,b,c,d,e,f)` as translation, rotation in degrees and scale; skew is dropped.
pub(super) fn decompose(args: &str) -> Option<([f64; 2], f64, [f64; 2])> {
    let v: Vec<f64> = split_top(args, |c| c == ',').into_iter().map(number).collect::<Option<_>>()?;
    let &[a, b, c, d, e, f] = v.as_slice() else { return None };
    let sx = a.hypot(b);
    let (angle, sy) = if sx > 0.0 { (b.atan2(a).to_degrees(), (a * d - b * c) / sx) } else { (0.0, c.hypot(d)) };
    Some(([e, f], angle, [sx, sy]))
}

pub(super) fn degrees(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(v) = s.strip_suffix("rad") {
        return number(v).map(f64::to_degrees);
    }
    if let Some(v) = s.strip_suffix("turn") {
        return number(v).map(|v| v * 360.0);
    }
    number(s.strip_suffix("deg").unwrap_or(s))
}

/// `(name, args, whole text)` of each transform function.
pub(super) fn transform_fns(value: &str) -> Vec<(&str, &str, &str)> {
    split_top(value, char::is_whitespace)
        .into_iter()
        .filter_map(|f| f.split_once('(').and_then(|(n, a)| Some((n, a.strip_suffix(')')?, f))))
        .collect()
}

pub(super) struct Layout {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub px: [f64; 2],
    /// Size-relative translation, 1 = 100%.
    pub pct: [f64; 2],
    rotation: Option<f64>,
    pub scale: Option<[f64; 2]>,
    rot_xy: [f64; 2],
    z: f64,
    sized: bool,
}

pub(super) struct Context<'a> {
    pub dom: &'a Dom<'a>,
    pub root: usize,
    /// Direct children of the root with their unique (possibly generated) ids.
    pub layers: Vec<(usize, String)>,
    rules: Vec<(Vec<String>, Vec<super::dom::Decl>)>,
    variables: Css,
    pub comp: (f64, f64),
}

const INHERITED: [&str; 8] =
    ["color", "font-family", "font-size", "font-weight", "font-style", "text-align", "letter-spacing", "line-height"];

fn is_layer_tag(tag: &str) -> bool {
    !matches!(tag, "script" | "style" | "link" | "meta" | "template" | "noscript" | "title" | "br")
}

pub(super) fn unique_id(base: &str, taken: &BTreeSet<String>) -> String {
    let mut n = 1usize;
    loop {
        let id = format!("{base}-{n}");
        if !taken.contains(&id) {
            return id;
        }
        n += 1;
    }
}

impl<'a> Context<'a> {
    pub fn new(dom: &'a Dom<'a>) -> Option<Self> {
        let root = dom.elements().find(|(_, n)| n.attr("data-composition-id").is_some())?.0;
        let (mut rules, mut variables) = (Vec::new(), Css::new());
        for (_, style) in dom.elements().filter(|(_, n)| n.tag == "style") {
            let css = dom.slice(style.inner);
            for (prelude, body) in parse_rules(css).into_iter().filter(|r| !r.0.starts_with('@')) {
                let decls = parse_decls(&css[body.0..body.1], false);
                let selectors: Vec<String> = split_top(&prelude, |c| c == ',').into_iter().map(str::to_owned).collect();
                if selectors.iter().any(|s| s == ":root") {
                    variables.extend(decls.iter().filter(|d| d.name.starts_with("--")).map(|d| (d.name.clone(), d.value.clone())));
                }
                rules.push((selectors, decls));
            }
        }
        let mut taken: BTreeSet<String> = dom.elements().filter_map(|(_, n)| n.value("id").map(str::to_owned)).collect();
        let (mut used, mut layers) = (BTreeSet::new(), Vec::new());
        for n in dom.children(root) {
            let node = &dom.nodes[n];
            if node.kind != NodeKind::Element || !is_layer_tag(&node.tag) {
                continue;
            }
            let own = node.value("id").filter(|v| !v.is_empty());
            let id = match own {
                Some(id) if !used.contains(id) => id.to_owned(),
                _ => unique_id(own.unwrap_or(&node.tag), &taken),
            };
            taken.insert(id.clone());
            used.insert(id.clone());
            layers.push((n, id));
        }
        let mut cx = Self { dom, root, layers, rules, variables, comp: (1920.0, 1080.0) };
        let css = cx.computed(root);
        let dim = |a: &str, p: &str, d: f64| {
            let v = dom.nodes[root].value(a).and_then(number).or_else(|| css.get(p).and_then(|v| number(v)));
            v.filter(|v| *v >= 1.0).unwrap_or(d).round().min(16384.0)
        };
        cx.comp = (dim("data-width", "width", 1920.0), dim("data-height", "height", 1080.0));
        Some(cx)
    }

    /// Cascaded, `var()`-resolved CSS with inherited text properties.
    pub fn computed(&self, n: usize) -> Css {
        let mut chain = vec![n];
        while let Some(&at) = chain.last().filter(|&&at| at != 0) {
            chain.push(self.dom.nodes[at].parent);
        }
        let mut css = self.variables.clone();
        for &at in chain.iter().rev() {
            css.retain(|k, _| k.starts_with("--") || INHERITED.contains(&k.as_str()));
            let inline = self.dom.nodes[at].value("style").map(|s| parse_decls(s, false)).unwrap_or_default();
            let mut found = Vec::new();
            for (selectors, decls) in &self.rules {
                if let Some(s) = selectors.iter().filter(|s| selector_matches(self.dom, at, s)).map(|s| specificity(s)).max() {
                    found.extend(decls.iter().map(|d| ((d.important, false, s), d)));
                }
            }
            found.extend(inline.iter().map(|d| ((d.important, true, (0, 0)), d)));
            found.sort_by_key(|f| f.0);
            for (_, d) in found.iter().filter(|f| f.1.name.starts_with("--")) {
                css.insert(d.name.clone(), d.value.clone());
            }
            let env = css.clone();
            let font = env.get("font-size").and_then(|v| number(v)).unwrap_or(16.0);
            for (_, d) in found.iter().filter(|f| !f.1.name.starts_with("--")) {
                let value = resolve_vars(&d.value, &env);
                if !value.is_empty() {
                    apply_decl(&mut css, &d.name, &value);
                }
            }
            if let Some(px) = css.get("font-size").and_then(|v| length(v, font, font, self.comp)) {
                css.insert("font-size".to_owned(), format!("{px}px"));
            }
        }
        css
    }

    /// The node supplying kind and source: the only `img`/`video`/`svg` inside a textless
    /// wrapper `div`, else the layer itself.
    fn media(&self, n: usize, text: &str) -> usize {
        if self.dom.nodes[n].tag != "div" || !text.is_empty() {
            return n;
        }
        let (mut i, mut found) = (n + 1, None);
        while i < self.dom.nodes[n].end {
            let node = &self.dom.nodes[i];
            if matches!(node.tag.as_str(), "img" | "video" | "svg") {
                if found.replace(i).is_some() {
                    return n;
                }
                i = node.end.max(i + 1);
            } else {
                i += 1;
            }
        }
        found.unwrap_or(n)
    }

    fn source(&self, n: usize) -> Option<&str> {
        let own = self.dom.nodes[n].value("src").filter(|v| !v.is_empty());
        own.or_else(|| {
            let mut sources = self.dom.children(n).filter(|&i| self.dom.nodes[i].tag == "source");
            sources.find_map(|i| self.dom.nodes[i].value("src").filter(|v| !v.is_empty()))
        })
    }

    fn kind(&self, n: usize, css: &Css, text: &str) -> HfElementKind {
        let node = &self.dom.nodes[n];
        let forced = node.value("data-kind").and_then(|k| serde_json::from_value(serde_json::json!(k)).ok());
        if let Some(kind) = forced {
            return kind;
        }
        match self.dom.nodes[self.media(n, text)].tag.as_str() {
            "video" => HfElementKind::Video,
            "img" => HfElementKind::Image,
            "audio" => HfElementKind::Audio,
            "svg" => HfElementKind::Svg,
            _ if node.attr("data-composition-src").is_some() => HfElementKind::Composition,
            _ if !text.is_empty() => HfElementKind::Text,
            _ if background(css).is_some() || css.contains_key("border") => HfElementKind::Shape,
            _ => HfElementKind::Null,
        }
    }

    pub fn layout(&self, n: usize, css: &Css) -> Layout {
        let text = self.dom.flat_text(n, false);
        let kind = self.kind(n, css, &text);
        let node = &self.dom.nodes[n];
        let (cw, ch) = self.comp;
        let font = css.get("font-size").and_then(|v| number(v)).unwrap_or(16.0);
        let media = &self.dom.nodes[self.media(n, &text)];
        let len = |p: &str, basis: f64| css.get(p).and_then(|v| length(v, basis, font, self.comp));
        let (left, right, top, bottom) = (len("left", cw), len("right", cw), len("top", ch), len("bottom", ch));
        let size = |p: &str, a: Option<f64>, b: Option<f64>, basis: f64| {
            len(p, basis)
                .or_else(|| node.value(p).or_else(|| media.value(p)).and_then(|v| length(v, basis, font, self.comp)))
                .or_else(|| Some((basis - a? - b?).max(0.0)))
        };
        let (width, height) = (size("width", left, right, cw), size("height", top, bottom, ch));
        let (dw, dh) = match kind {
            HfElementKind::Text => {
                let line = |l: &str| l.chars().map(|c| if c >= '\u{2e80}' { font } else { font * 0.62 }).sum::<f64>();
                let widest = text.split('\n').map(line).fold(0.0, f64::max) + font * 0.25;
                let w = width.unwrap_or_else(|| widest.min((cw - left.unwrap_or(0.0)).max(font))).max(1.0);
                let rows: f64 = text.split('\n').map(|l| (line(l) / w).ceil().max(1.0)).sum();
                (w.ceil(), (rows * font * 1.2).ceil())
            }
            HfElementKind::Camera | HfElementKind::Light | HfElementKind::Audio => (0.0, 0.0),
            HfElementKind::Null | HfElementKind::Shape => (100.0, 100.0),
            _ => (cw, ch),
        };
        let sized = width.is_some() && height.is_some();
        let (width, height) = (width.unwrap_or(dw).max(0.0), height.unwrap_or(dh).max(0.0));
        let mut out = Layout {
            left: left.or_else(|| right.map(|r| cw - r - width)).unwrap_or(0.0),
            top: top.or_else(|| bottom.map(|b| ch - b - height)).unwrap_or(0.0),
            width, height, sized, px: [0.0; 2], pct: [0.0; 2], rotation: None, scale: None, rot_xy: [0.0; 2], z: 0.0,
        };
        for (name, args, _) in transform_fns(css.get("transform").map_or("", String::as_str)) {
            let args = split_top(args, |c| c == ',');
            let get = |i: usize| args.get(i).copied().unwrap_or("");
            let angle = degrees(get(0)).unwrap_or(0.0);
            let x = number(get(0)).unwrap_or(1.0);
            let mut shift = |axis: usize, v: &str| {
                if let Some(v) = linear(v, font, self.comp) {
                    out.px[axis] += v.px;
                    out.pct[axis] += v.fraction;
                }
            };
            let old = out.scale.unwrap_or([1.0; 2]);
            match name {
                "matrix" => {
                    if let Some((t, turn, s)) = decompose(&args.join(",")) {
                        out.px = [out.px[0] + t[0], out.px[1] + t[1]];
                        *out.rotation.get_or_insert(0.0) += turn;
                        out.scale = Some([old[0] * s[0], old[1] * s[1]]);
                    }
                }
                "translate" | "translate3d" => {
                    shift(0, get(0));
                    shift(1, get(1));
                }
                "translateX" => shift(0, get(0)),
                "translateY" => shift(1, get(0)),
                "translateZ" => out.z += number(get(0)).unwrap_or(0.0),
                "rotate" | "rotateZ" => *out.rotation.get_or_insert(0.0) += angle,
                "rotateX" => out.rot_xy[0] += angle,
                "rotateY" => out.rot_xy[1] += angle,
                "scale" => out.scale = Some([old[0] * x, old[1] * number(get(1)).unwrap_or(x)]),
                "scaleX" => out.scale = Some([old[0] * x, old[1]]),
                "scaleY" => out.scale = Some([old[0], old[1] * x]),
                _ => {}
            }
        }
        out
    }

    fn document(&self) -> CompositionDocument {
        use DiagnosticSeverity::Warning;
        let node = &self.dom.nodes[self.root];
        let positive = |a: &str| node.value(a).and_then(seconds).filter(|v| *v > 0.0);
        let mut out = Vec::new();
        for (attr, code) in
            [("data-width", "missing-dimensions"), ("data-height", "missing-dimensions"), ("data-duration", "missing-duration")]
        {
            if positive(attr).is_none() {
                out.push(diag(Warning, code, format!("Composition has no valid {attr}"), None, Some(attr), Some(node.open)));
            }
        }
        let known = positive("data-duration");
        let duration = known.unwrap_or_else(|| {
            let end = self.layers.iter().map(|(n, _)| {
                let v = |a| self.dom.nodes[*n].value(a).and_then(seconds).unwrap_or(0.0);
                v("data-start") + v("data-duration")
            });
            Some(end.fold(0.0, f64::max)).filter(|v| *v > 0.0).unwrap_or(5.0)
        });
        let mut elements: Vec<HfElement> =
            self.layers.iter().map(|(n, id)| self.element(*n, id, duration, &mut out)).collect();
        super::gsap::merge(self, &mut elements, &mut out);
        for e in &mut elements {
            sort_keys(&mut e.keyframes);
        }
        let (w, h) = self.comp;
        let body = self.dom.elements().find(|(_, n)| n.tag == "body").map(|(i, _)| self.computed(i));
        CompositionDocument {
            composition_id: node.value("data-composition-id").filter(|v| !v.is_empty()).unwrap_or("main").to_owned(),
            width: w as u32,
            height: h as u32,
            fps: positive("data-fps").unwrap_or(30.0).clamp(1.0, 240.0),
            duration,
            resolution_preset: if w > h { "landscape" } else if w < h { "portrait" } else { "square" }.to_owned(),
            background: background(&self.computed(self.root))
                .or_else(|| background(&body?))
                .unwrap_or_else(|| "#000000".to_owned()),
            elements,
            variables: self.variables.clone(),
            frame_tokens: BTreeMap::new(),
            diagnostics: out,
            raw_html: self.dom.html.to_owned(),
            base_dir: None,
        }
    }

    fn element(&self, n: usize, id: &str, comp_end: f64, out: &mut Vec<HfDiagnostic>) -> HfElement {
        use DiagnosticSeverity::{Error, Info, Warning};
        let node = &self.dom.nodes[n];
        let css = self.computed(n);
        let text = self.dom.flat_text(n, false);
        let kind = self.kind(n, &css, &text);
        let l = self.layout(n, &css);
        let media = self.media(n, &text);
        let mut report = |s, code: &str, attr: Option<&str>, message: String| {
            let span = attr.and_then(|a| node.attr(a)).map_or(node.open, |a| a.span);
            out.push(diag(s, code, message, Some(id), attr, Some(span)));
        };
        match node.value("id") {
            None | Some("") => report(Warning, "missing-id", None, format!("<{}> has no id; using \"{id}\"", node.tag)),
            Some(raw) if raw != id => report(Error, "duplicate-id", Some("id"), format!("id \"{raw}\" is already used")),
            _ => {}
        }
        if node.attr("data-composition-src").is_some() {
            report(Info, "nested-composition", Some("data-composition-src"), "External compositions are not loaded".to_owned());
        }
        if !l.sized && matches!(kind, HfElementKind::Image | HfElementKind::Video | HfElementKind::Shape | HfElementKind::Svg) {
            report(Warning, "missing-dimensions", None, format!("\"{id}\" has no width/height"));
        }
        let start = node.value("data-start").and_then(seconds).unwrap_or(0.0);
        let duration = node.value("data-duration").and_then(seconds).unwrap_or(comp_end - start).max(0.0);
        if start >= comp_end || start + duration > comp_end + 1e-6 {
            report(Warning, "element-past-end", Some("data-duration"), format!("\"{id}\" runs past {comp_end}s"));
        }
        let vfx_effects: Vec<HfEffectSpec> = json(node.value("data-vfx")).unwrap_or_else(|e| {
            report(Error, "invalid-vfx-json", Some("data-vfx"), e);
            Vec::new()
        });
        for fx in vfx_effects.iter().filter(|f| rattlefx_engine::effects::find_effect(&f.effect_id).is_none()) {
            report(Error, "unknown-effect", Some("data-vfx"), format!("Unknown effect \"{}\"", fx.effect_id));
        }
        let keyframes: Vec<HfKeyframeSpec> = json(node.value("data-keyframes")).unwrap_or_else(|e| {
            report(Error, "invalid-keyframes-json", Some("data-keyframes"), e);
            Vec::new()
        });
        let expressions = json(node.value("data-expressions")).unwrap_or_else(|e| {
            report(Error, "invalid-expressions-json", Some("data-expressions"), e);
            BTreeMap::new()
        });
        let num = |a: &str, d: f64| node.value(a).and_then(number).unwrap_or(d);
        let owned = |a: &str| node.value(a).filter(|v| !v.is_empty()).map(str::to_owned);
        let flag = |a: &str, d: bool| node.value(a).map_or(d, |v| !matches!(v, "false" | "0"));
        let prop = |p: &str| css.get(p).cloned();
        let hash = id.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        HfElement {
            id: id.to_owned(),
            hf_id: owned("data-hf-id").unwrap_or_else(|| format!("hf-{hash:08x}")),
            tag: node.tag.clone(),
            kind,
            name: owned("data-name").unwrap_or_else(|| id.to_owned()),
            start,
            duration,
            track_index: num("data-track-index", 0.0) as i32,
            track_kind: owned("data-track-kind"),
            trim_start: num("data-media-start", 0.0),
            playback_rate: num("data-playback-rate", 1.0),
            volume: num("data-volume", 1.0),
            rect: HfRect {
                x: l.left + l.px[0] + l.pct[0] * l.width,
                y: l.top + l.px[1] + l.pct[1] * l.height,
                width: l.width,
                height: l.height,
            },
            style: HfElementStyle {
                background: background(&css),
                color: prop("color"),
                font_family: prop("font-family"),
                font_size: css.get("font-size").and_then(|v| number(v)),
                font_weight: css.get("font-weight").and_then(|v| match v.as_str() {
                    "normal" => Some(400),
                    "bold" | "bolder" => Some(700),
                    v => v.parse().ok(),
                }),
                text_align: prop("text-align"),
                border_radius: css.get("border-radius").and_then(|v| {
                    let first = *split_top(v, char::is_whitespace).first()?;
                    length(first, l.width.min(l.height), 16.0, self.comp)
                }),
                opacity: css.get("opacity").and_then(|v| length(v, 1.0, 1.0, self.comp)),
                rotation: l.rotation,
                scale_x: l.scale.map(|s| s[0]),
                scale_y: l.scale.map(|s| s[1]),
                blend_mode: prop("mix-blend-mode"),
                css_raw: css.iter().filter(|(k, _)| !k.starts_with("--")).map(|(k, v)| (k.clone(), v.clone()))
                    .chain(node.attrs.iter().filter(|a| a.name.starts_with("data-")).map(|a| (a.name.clone(), a.value.clone())))
                    .collect(),
            },
            vfx_effects,
            keyframes,
            expressions,
            mask_path: owned("data-mask-path"),
            mask_mode: owned("data-mask-mode"),
            track_matte: owned("data-track-matte"),
            is_3d: flag("data-3d", false),
            pos_z: num("data-pos-z", 0.0) + l.z,
            rot_xyz: [num("data-rot-x", 0.0) + l.rot_xy[0], num("data-rot-y", 0.0) + l.rot_xy[1], num("data-rot-z", 0.0)],
            casts_shadows: flag("data-casts-shadows", false),
            accepts_shadows: flag("data-accepts-shadows", true),
            text: (kind == HfElementKind::Text).then_some(text),
            src: self.source(media).map(str::to_owned).or_else(|| owned("data-composition-src")),
            svg_markup: (kind == HfElementKind::Svg).then(|| self.dom.slice(self.dom.nodes[media].span).to_owned()),
            html_span: node.span,
            parent: None,
            timed: node.value("data-start").is_some() || node.value("data-duration").is_some(),
            lines: Vec::new(),
            layer_styles: Vec::new(),
            attrs: BTreeMap::new(),
        }
    }
}

fn json<T: DeserializeOwned + Default>(raw: Option<&str>) -> Result<T, String> {
    raw.map_or_else(|| Ok(T::default()), |r| serde_json::from_str(r).map_err(|e| e.to_string()))
}

fn background(css: &Css) -> Option<String> {
    ["background-color", "background"].iter().find_map(|k| css.get(*k)).filter(|v| *v != "none").cloned()
}

pub(super) fn sort_keys(keys: &mut [HfKeyframeSpec]) {
    keys.sort_by(|a, b| a.time.total_cmp(&b.time).then_with(|| a.property.cmp(&b.property)));
}
