//! Inline GSAP with literal arguments -> `HfElement::keyframes` in composition seconds.
//!
//! The script is never executed. Calls on `gsap` and on `gsap.timeline()` variables are read from
//! the token stream; whatever is not a literal is skipped with one info diagnostic per call.

use std::collections::{BTreeMap, BTreeSet};

use hyperframes_bridge::api::{DiagnosticSeverity, HfDiagnostic, HfElement, HfKeyframeSpec};

use super::dom::Span;
use super::parse::{Context, degrees, diag, number, selector_matches, split_top, transform_fns};

const EPS: f64 = 1e-6;
/// A value jump needs two keys; the outgoing one moves this much earlier.
const JUMP: f64 = 1e-3;
const MAX_ITERATIONS: usize = 50;
const MAX_DEPTH: usize = 32;
const MAX_TIME: f64 = 1e6;
const MAX_VALUE: f64 = 1e9;

// ---- JS literal scanner ----

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    Punct(char),
}

fn tokenize(src: &str) -> Vec<(Tok, Span)> {
    let mut out: Vec<(Tok, Span)> = Vec::new();
    let mut i = 0;
    while let Some(c) = src[i..].chars().next() {
        let rest = &src[i..];
        let start = i;
        i += c.len_utf8();
        if c.is_whitespace() {
            continue;
        }
        if rest.starts_with("//") {
            i = start + rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        if let Some(after) = rest.strip_prefix("/*") {
            i = after.find("*/").map_or(src.len(), |e| start + e + 4);
            continue;
        }
        let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let tok = if matches!(c, '"' | '\'' | '`') {
            let (text, end, literal) = string(src, i, c);
            i = end;
            if literal { Tok::Str(text) } else { Tok::Punct('`') }
        } else if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
            let mut last = c;
            while let Some(n) = src[i..].chars().next() {
                if !(ident(n) || n == '.' || (matches!(n, '+' | '-') && matches!(last, 'e' | 'E'))) {
                    break;
                }
                last = n;
                i += n.len_utf8();
            }
            match src[start..i].replace('_', "").parse::<f64>() {
                Ok(v) if v.is_finite() => Tok::Num(v),
                _ => Tok::Punct('?'),
            }
        } else if ident(c) {
            i = start + rest.find(|c| !ident(c)).unwrap_or(rest.len());
            Tok::Ident(src[start..i].to_owned())
        } else if c == '/' && regex_allowed(out.last()) {
            i = regex_end(src, i);
            Tok::Punct('/')
        } else {
            Tok::Punct(c)
        };
        out.push((tok, (start, i)));
    }
    out
}

fn regex_allowed(prev: Option<&(Tok, Span)>) -> bool {
    match prev {
        None => true,
        Some((Tok::Punct(p), _)) => !matches!(p, ')' | ']' | '}'),
        Some((Tok::Ident(w), _)) => w == "return" || w == "typeof",
        Some(_) => false,
    }
}

/// End of a regex literal whose body starts at `from`; `from` itself when the line has no end slash.
fn regex_end(src: &str, from: usize) -> usize {
    let (mut escaped, mut class) = (false, false);
    for (i, c) in src[from..].char_indices() {
        match c {
            '\n' => break,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '/' if !class => return from + i + 1,
            _ => {}
        }
    }
    from
}

/// `(text, end, is literal)`; unterminated quotes stop at the line end.
fn string(src: &str, from: usize, quote: char) -> (String, usize, bool) {
    let (mut out, mut literal) = (String::new(), true);
    let mut chars = src[from..].char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            c if c == quote => return (out, from + i + c.len_utf8(), literal),
            '\n' if quote != '`' => return (out, from + i, false),
            '$' if quote == '`' && chars.peek().is_some_and(|n| n.1 == '{') => literal = false,
            '\\' => match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, '\n')) | None => {}
                Some((_, c)) => out.push(c),
            },
            c => out.push(c),
        }
    }
    (out, src.len(), false)
}

#[derive(Clone, Debug)]
enum Value {
    Num(f64),
    Str(String),
    Bool(bool),
    Obj(Vars),
    Arr(Vec<Arg>),
    /// Anything that would need evaluation.
    Other,
}

#[derive(Clone, Debug)]
struct Arg {
    value: Value,
    span: Span,
}

type Vars = Vec<(String, Arg)>;

struct Parser<'t> {
    toks: &'t [(Tok, Span)],
    at: usize,
}

impl Parser<'_> {
    fn punct(&self, c: char) -> bool {
        self.toks.get(self.at).is_some_and(|t| t.0 == Tok::Punct(c))
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.punct(c);
        self.at += usize::from(hit);
        hit
    }

    /// Skips to the `,`, `;` or closing bracket that ends the current expression.
    fn skip(&mut self) {
        let mut depth = 0usize;
        while let Some((tok, _)) = self.toks.get(self.at) {
            match tok {
                Tok::Punct('(' | '[' | '{') => depth += 1,
                Tok::Punct(')' | ']' | '}') if depth == 0 => return,
                Tok::Punct(')' | ']' | '}') => depth -= 1,
                Tok::Punct(',' | ';') if depth == 0 => return,
                _ => {}
            }
            self.at += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Arg {
        let from = self.at;
        let mut value = self.literal(depth);
        let ends = |p: &Self| p.toks.get(p.at).is_none_or(|t| matches!(t.0, Tok::Punct(',' | ';' | ')' | ']' | '}')));
        if matches!(value, Value::Other) || !ends(self) {
            value = Value::Other;
            self.at = from;
            self.skip();
        }
        let start = self.toks.get(from).map_or(0, |t| t.1.0);
        let end = self.at.checked_sub(1).and_then(|i| self.toks.get(i)).map_or(start, |t| t.1.1.max(start));
        Arg { value, span: (start, end) }
    }

    fn literal(&mut self, depth: usize) -> Value {
        let Some((tok, _)) = self.toks.get(self.at) else { return Value::Other };
        self.at += 1;
        match tok {
            Tok::Num(v) => Value::Num(*v),
            Tok::Str(s) => Value::Str(s.clone()),
            Tok::Ident(w) if w == "true" || w == "false" => Value::Bool(w == "true"),
            Tok::Punct(sign @ ('-' | '+')) => match self.toks.get(self.at) {
                Some((Tok::Num(v), _)) => {
                    self.at += 1;
                    Value::Num(if *sign == '-' { -v } else { *v })
                }
                _ => Value::Other,
            },
            Tok::Punct('[') if depth < MAX_DEPTH => self.list(']', depth + 1).map_or(Value::Other, Value::Arr),
            Tok::Punct('{') if depth < MAX_DEPTH => self.object(depth + 1).map_or(Value::Other, Value::Obj),
            _ => Value::Other,
        }
    }

    /// Comma-separated values up to `close`; `None` when the bracket never closes.
    fn list(&mut self, close: char, depth: usize) -> Option<Vec<Arg>> {
        let mut out = Vec::new();
        loop {
            if self.eat(close) {
                return Some(out);
            }
            self.toks.get(self.at)?;
            out.push(self.value(depth));
            if !self.eat(',') && !self.punct(close) {
                return None;
            }
        }
    }

    fn object(&mut self, depth: usize) -> Option<Vars> {
        let mut out = Vars::new();
        loop {
            if self.eat('}') {
                return Some(out);
            }
            let (tok, span) = self.toks.get(self.at)?;
            let key = match tok {
                Tok::Ident(s) | Tok::Str(s) => s.clone(),
                _ => "computed key".to_owned(),
            };
            self.at += 1;
            let arg = if self.eat(':') {
                self.value(depth)
            } else {
                self.at -= 1;
                self.skip();
                Arg { value: Value::Other, span: *span }
            };
            out.push((key, arg));
            if !self.eat(',') && !self.punct('}') {
                return None;
            }
        }
    }
}

// ---- Eases ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Curve {
    Linear,
    Hold,
    Bezier([f64; 4]),
}

/// `(progress, value, curve leaving the point)`, from `(0, 0)` to `(1, 1)`.
type Ease = Vec<(f64, f64, Curve)>;

fn single(curve: Curve) -> Ease {
    vec![(0.0, 0.0, curve), (1.0, 1.0, Curve::Linear)]
}

fn reversed(ease: &Ease) -> Ease {
    let n = ease.len();
    (0..n)
        .rev()
        .map(|i| {
            let curve = match i.checked_sub(1).map(|p| ease[p].2) {
                Some(Curve::Bezier([a, b, c, d])) => Curve::Bezier([1.0 - c, 1.0 - d, 1.0 - a, 1.0 - b]),
                Some(c) => c,
                None => Curve::Linear,
            };
            (1.0 - ease[i].0, 1.0 - ease[i].1, curve)
        })
        .collect()
}

fn parse_ease(name: &str) -> Option<Ease> {
    let name = name.trim();
    let (head, args) = match name.split_once('(') {
        Some((h, a)) => (h, a.strip_suffix(')')?.split(',').map(number).collect::<Option<Vec<f64>>>()?),
        None => (name, Vec::new()),
    };
    let (family, dir) = head.split_once('.').unwrap_or((head, "out"));
    let dir = match dir {
        "in" | "easeIn" => 0,
        "out" | "easeOut" => 1,
        "inOut" | "easeInOut" => 2,
        "easeNone" => return Some(single(Curve::Linear)),
        _ => return None,
    };
    const T: f64 = 1.0 / 3.0;
    let table: [[f64; 4]; 3] = match family {
        "none" | "linear" | "power0" => return Some(single(Curve::Linear)),
        // Single-cubic polynomials are exact with x control points at 1/3 and 2/3.
        "power1" | "quad" => [[T, 0.0, 2.0 * T, T], [T, 2.0 * T, 2.0 * T, 1.0], [0.45, 0.0, 0.55, 1.0]],
        "power2" | "cubic" => [[T, 0.0, 2.0 * T, 0.0], [T, 1.0, 2.0 * T, 1.0], [0.65, 0.0, 0.35, 1.0]],
        "power3" | "quart" => [[0.5, 0.0, 0.75, 0.0], [0.25, 1.0, 0.5, 1.0], [0.76, 0.0, 0.24, 1.0]],
        "power4" | "quint" | "strong" => [[0.64, 0.0, 0.78, 0.0], [0.22, 1.0, 0.36, 1.0], [0.83, 0.0, 0.17, 1.0]],
        "sine" => [[0.12, 0.0, 0.39, 0.0], [0.61, 1.0, 0.88, 1.0], [0.37, 0.0, 0.63, 1.0]],
        "expo" => [[0.7, 0.0, 0.84, 0.0], [0.16, 1.0, 0.3, 1.0], [0.87, 0.0, 0.13, 1.0]],
        "circ" => [[0.55, 0.0, 1.0, 0.45], [0.0, 0.55, 0.45, 1.0], [0.85, 0.0, 0.15, 1.0]],
        "back" => {
            let s = args.first().copied().unwrap_or(1.70158).clamp(0.0, 100.0);
            let both = s * 0.353;
            [[T, 0.0, 2.0 * T, -s * T], [T, 1.0 + s * T, 2.0 * T, 1.0], [0.68, -both, 0.32, 1.0 + both]]
        }
        "elastic" | "bounce" => return Some(oscillating(family == "elastic", dir, &args)),
        _ => return None,
    };
    Some(single(Curve::Bezier(table[dir])))
}

/// 6-10 straight segments through the extrema and crossings.
fn oscillating(elastic: bool, dir: usize, args: &[f64]) -> Ease {
    let both = dir == 2;
    let mut out: Ease = vec![(0.0, 0.0, Curve::Linear)];
    if elastic {
        let amp = args.first().copied().unwrap_or(1.0).clamp(1.0, 100.0);
        let period = args.get(1).copied().unwrap_or(if both { 0.45 } else { 0.3 }).clamp(0.05, 2.0);
        let shift = period / std::f64::consts::TAU * (1.0 / amp).asin();
        let quarters: &[f64] = if both { &[1.0, 2.0, 3.0, 4.0] } else { &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0] };
        for t in quarters.iter().map(|q| q * period / 4.0).filter(|t| *t < 0.999) {
            let wave = ((t - shift) * std::f64::consts::TAU / period).sin();
            out.push((t, 1.0 + amp * (-10.0 * t).exp2() * wave, Curve::Linear));
        }
    } else {
        let points: &[(f64, f64)] = if both {
            &[(0.5, 0.25), (1.0, 1.0), (1.5, 0.75), (2.0, 1.0)]
        } else {
            &[(0.5, 0.25), (1.0, 1.0), (1.5, 0.75), (2.0, 1.0), (2.25, 0.9375), (2.5, 1.0), (2.625, 0.984_375)]
        };
        out.extend(points.iter().map(|(t, v)| (t / 2.75, *v, Curve::Linear)));
    }
    out.push((1.0, 1.0, Curve::Linear));
    match dir {
        0 => reversed(&out),
        1 => out,
        _ => {
            let first = reversed(&out);
            let head = first[..first.len() - 1].iter().map(|p| (p.0 / 2.0, p.1 / 2.0, p.2));
            head.chain(out.iter().map(|p| (0.5 + p.0 / 2.0, 0.5 + p.1 / 2.0, p.2))).collect()
        }
    }
}

/// Value at `x` and the renormalised curve covering `0..x`.
fn split_curve(curve: Curve, x: f64) -> (f64, Curve) {
    let Curve::Bezier([x1, y1, x2, y2]) = curve else {
        return (if curve == Curve::Hold { 0.0 } else { x }, curve);
    };
    let mix = |a: f64, b: f64, u: f64| a + (b - a) * u;
    // Control points of the left half: P01, P012, P0123.
    let left = |a: f64, b: f64, u: f64| {
        let (p, q, r) = (a * u, mix(a, b, u), mix(b, 1.0, u));
        let (s, t) = (mix(p, q, u), mix(q, r, u));
        [p, s, mix(s, t, u)]
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..50 {
        let mid = (lo + hi) / 2.0;
        if left(x1, x2, mid)[2] < x { lo = mid } else { hi = mid }
    }
    let (px, py) = (left(x1, x2, lo), left(y1, y2, lo));
    let part = if px[2] < 1e-9 || py[2].abs() < 1e-6 {
        Curve::Linear
    } else {
        Curve::Bezier([px[0] / px[2], py[0] / py[2], px[1] / px[2], py[1] / py[2]])
    };
    (py[2], part)
}

// ---- Tracks ----

#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    t: f64,
    v: f64,
    curve: Curve,
}

/// Keys of one property in time order; `rest` is the static value.
#[derive(Debug, PartialEq)]
struct Track {
    rest: f64,
    start: f64,
    keys: Vec<Key>,
}

impl Track {
    /// Drops everything after `t`, ending a running segment at its value there.
    fn cut(&mut self, t: f64) {
        let keep = self.keys.partition_point(|k| k.t <= t + EPS);
        if keep > 0 && keep < self.keys.len() {
            let (a, b) = (self.keys[keep - 1], self.keys[keep]);
            if t - a.t > EPS && a.curve != Curve::Hold {
                let (y, curve) = split_curve(a.curve, (t - a.t) / (b.t - a.t));
                self.keys[keep - 1].curve = curve;
                self.keys[keep] = Key { t, v: a.v + (b.v - a.v) * y, curve: Curve::Linear };
                self.keys.truncate(keep + 1);
                return;
            }
        }
        self.keys.truncate(keep);
    }

    fn current(&self) -> f64 {
        self.keys.last().map_or(self.rest, |k| k.v)
    }

    /// Adds `key` after the existing keys, keeping the gap before it constant.
    fn join(&mut self, key: Key, immediate: bool) {
        let n = self.keys.len();
        let enters_flat = n < 2 || self.keys[n - 2].curve == Curve::Hold || self.keys[n - 1].t - self.keys[n - 2].t <= 2.0 * JUMP;
        match self.keys.last_mut() {
            None if !immediate && key.t > self.start + EPS && (key.v - self.rest).abs() > EPS => {
                self.keys.push(Key { t: self.start, v: self.rest, curve: Curve::Hold });
            }
            None => {}
            Some(last) if last.t < key.t - EPS => last.curve = Curve::Hold,
            Some(last) if (last.v - key.v).abs() <= EPS || enters_flat => {
                self.keys.pop();
            }
            Some(last) => {
                last.t -= JUMP;
                last.curve = Curve::Hold;
            }
        }
        self.keys.push(key);
    }

    fn segment(&mut self, start: f64, duration: f64, from: f64, to: f64, ease: &Ease, immediate: bool) {
        if duration <= EPS {
            return self.join(Key { t: start, v: to, curve: Curve::Linear }, false);
        }
        for (i, (p, y, curve)) in ease.iter().enumerate() {
            let key = Key { t: start + duration * p, v: from + (to - from) * y, curve: *curve };
            if i == 0 { self.join(key, immediate) } else { self.keys.push(key) }
        }
    }
}

// ---- Timelines and calls ----

#[derive(Default)]
struct Timeline {
    defaults: Vars,
    offset: f64,
    end: f64,
    /// Start and end of the most recently added tween.
    previous: (f64, f64),
    labels: BTreeMap<String, f64>,
}

impl Timeline {
    /// Resolves a position parameter; an unknown label is created at the end, as GSAP does.
    fn position(&mut self, arg: Option<&Arg>) -> Option<f64> {
        let at = match arg.map(|a| &a.value) {
            None => self.end,
            Some(Value::Num(v)) => *v,
            Some(Value::Str(s)) => {
                let s = s.trim();
                let relative = |s: &str| match s.strip_prefix("+=") {
                    Some(n) => number(n),
                    None => s.strip_prefix("-=").and_then(number).map(|v| -v),
                };
                let offset = |s: &str| if s.trim().is_empty() { Some(0.0) } else { relative(s.trim()).or_else(|| number(s)) };
                if let Some(rest) = s.strip_prefix('<') {
                    self.previous.0 + offset(rest)?
                } else if let Some(rest) = s.strip_prefix('>') {
                    self.previous.1 + offset(rest)?
                } else if s.starts_with("+=") || s.starts_with("-=") {
                    self.end + relative(s)?
                } else if let Some(v) = number(s) {
                    v
                } else {
                    let split = s.find("+=").or_else(|| s.find("-=")).unwrap_or(s.len());
                    let shift = offset(&s[split..])?;
                    *self.labels.entry(s[..split].trim().to_owned()).or_insert(self.end) + shift
                }
            }
            Some(_) => return None,
        };
        Some(at.clamp(0.0, MAX_TIME))
    }
}

/// A property endpoint before the current value is known.
#[derive(Clone, Copy, Debug)]
enum End {
    /// In GSAP's own space; px translation still needs the layout offset.
    Absolute(f64),
    Relative(f64),
}

struct Tween {
    layer: usize,
    property: &'static str,
    from: Option<End>,
    to: Option<End>,
    immediate: bool,
    duration: f64,
    ease: Ease,
    /// `(start, reversed)` of every iteration.
    runs: Vec<(f64, bool)>,
}

/// Dialect properties driven by a GSAP one.
fn properties(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "x" | "translateX" => &["x"],
        "y" | "translateY" => &["y"],
        "z" | "translateZ" => &["z"],
        "scale" => &["scale_x", "scale_y"],
        "scaleX" => &["scale_x"],
        "scaleY" => &["scale_y"],
        "rotation" | "rotate" | "rotationZ" | "rotateZ" => &["rotation"],
        "rotationX" | "rotateX" => &["rotation_x"],
        "rotationY" | "rotateY" => &["rotation_y"],
        "opacity" | "autoAlpha" | "alpha" => &["opacity"],
        _ => return None,
    })
}

/// Vars that configure the tween and have no visual result to report.
fn is_control(name: &str) -> bool {
    matches!(
        name,
        "duration" | "ease" | "delay" | "repeat" | "repeatDelay" | "yoyo" | "stagger" | "id" | "overwrite" | "paused"
            | "immediateRender" | "force3D" | "lazy" | "data" | "inherit" | "willChange" | "defaults"
            | "onStart" | "onUpdate" | "onComplete" | "onRepeat" | "onInterrupt" | "onReverseComplete"
            | "onStartParams" | "onUpdateParams" | "onCompleteParams" | "callbackScope"
    )
}

fn endpoint(name: &str, value: &Value) -> Option<End> {
    let angle = name.starts_with("rot");
    let parse = |s: &str| if angle { degrees(s) } else { number(s) };
    let end = match value {
        Value::Num(v) => End::Absolute(*v),
        Value::Str(s) => match (s.trim().strip_prefix("+="), s.trim().strip_prefix("-=")) {
            (Some(v), _) => End::Relative(parse(v)?),
            (_, Some(v)) => End::Relative(-parse(v)?),
            _ => End::Absolute(parse(s)?),
        },
        _ => return None,
    };
    let (End::Absolute(v) | End::Relative(v)) = end;
    (v.abs() <= MAX_VALUE).then_some(end)
}

/// Reasons a call is not fully converted; the first span locates the diagnostic.
type Problems = Vec<(String, Span)>;

struct Reader<'c, 'd> {
    cx: &'c Context<'d>,
    timelines: Vec<Timeline>,
    names: BTreeMap<String, usize>,
    defaults: Vars,
    tweens: Vec<Tween>,
}

impl Reader<'_, '_> {
    fn script(&mut self, src: &str, base: usize, out: &mut Vec<HfDiagnostic>) {
        let toks = tokenize(src);
        let ident = |i: usize| match toks.get(i) {
            Some((Tok::Ident(s), _)) => Some(s.as_str()),
            _ => None,
        };
        let punct = |i: usize, c: char| toks.get(i).is_some_and(|t| t.0 == Tok::Punct(c));
        let mut report = |problems: Problems| {
            let Some(&(_, (a, b))) = problems.first() else { return };
            let text: BTreeSet<String> = problems.into_iter().map(|p| p.0).collect();
            let message = text.into_iter().collect::<Vec<_>>().join("; ");
            out.push(diag(DiagnosticSeverity::Info, "gsap-unsupported", message, None, None, Some((base + a, base + b))));
        };
        let mut i = 0;
        while i < toks.len() {
            let member = i > 0 && punct(i - 1, '.') && !(i > 1 && matches!(ident(i - 2), Some("window" | "globalThis")));
            let Some(name) = ident(i).filter(|_| !member && punct(i + 1, '.')) else {
                i += 1;
                continue;
            };
            // `None` = the global `gsap` object, whose tweens start at time zero.
            let mut target = if name == "gsap" { None } else { self.names.get(name).copied() };
            if name != "gsap" && target.is_none() {
                i += 1;
                continue;
            }
            let first = i;
            i += 1;
            while let Some(method) = ident(i + 1).filter(|_| punct(i, '.') && punct(i + 2, '(')) {
                let call = toks[i + 1].1;
                let mut p = Parser { toks: &toks, at: i + 3 };
                let Some(args) = p.list(')', 0) else {
                    report(vec![(format!("{method}() is incomplete"), call)]);
                    // Resume inside the unreadable arguments.
                    i += 3;
                    break;
                };
                i = p.at;
                let mut problems = Problems::new();
                match (target, method) {
                    (None, "timeline") => {
                        let index = self.timeline(args.first(), &mut problems);
                        if let Some(var) = first.checked_sub(2).filter(|_| punct(first - 1, '=')).and_then(ident) {
                            self.names.insert(var.to_owned(), index);
                        }
                        target = Some(index);
                    }
                    (None, "defaults") => self.defaults = literals(args.first(), &mut problems),
                    (_, "to" | "from" | "fromTo" | "set") => self.tween(target, method, &args, call, &mut problems),
                    (Some(tl), "addLabel" | "add") if matches!(args.first(), Some(Arg { value: Value::Str(_), .. })) => {
                        if let Some(Arg { value: Value::Str(label), .. }) = args.first() {
                            match self.timelines[tl].position(args.get(1)) {
                                Some(at) => {
                                    self.timelines[tl].labels.insert(label.clone(), at);
                                }
                                None => problems.push(("Label position is not a literal".to_owned(), call)),
                            }
                        }
                    }
                    (
                        _,
                        "play" | "pause" | "restart" | "seek" | "progress" | "totalProgress" | "time" | "totalTime" | "call"
                        | "eventCallback" | "kill" | "invalidate" | "duration" | "totalDuration" | "addPause" | "then"
                        | "registerPlugin" | "config" | "killTweensOf",
                    ) => {}
                    _ => problems.push((format!("{method}() is not converted"), call)),
                }
                report(problems);
            }
        }
    }

    fn timeline(&mut self, arg: Option<&Arg>, problems: &mut Problems) -> usize {
        let vars = literals(arg, problems);
        let mut tl = Timeline::default();
        for (key, arg) in vars {
            match (key.as_str(), arg.value) {
                ("defaults", value) => tl.defaults = literals(Some(&Arg { value, span: arg.span }), problems),
                ("delay", Value::Num(v)) => tl.offset = v.clamp(0.0, MAX_TIME),
                ("repeat", Value::Num(0.0)) => {}
                ("repeat" | "delay", _) => problems.push((format!("Timeline {key} is not converted"), arg.span)),
                _ => {}
            }
        }
        self.timelines.push(tl);
        self.timelines.len() - 1
    }

    fn targets(&self, arg: &Arg, problems: &mut Problems) -> Vec<usize> {
        let mut out = Vec::new();
        let list = match &arg.value {
            Value::Arr(items) => items.as_slice(),
            _ => std::slice::from_ref(arg),
        };
        for item in list {
            let Value::Str(selector) = &item.value else {
                problems.push(("Target is not a literal selector".to_owned(), item.span));
                continue;
            };
            let parts = split_top(selector, |c| c == ',');
            for part in &parts {
                let hit = |l: &(usize, String)| selector_matches(self.cx.dom, l.0, part);
                if !self.cx.layers.iter().any(hit) {
                    problems.push((format!("\"{part}\" matches no layer"), item.span));
                }
            }
            for (i, (n, _)) in self.cx.layers.iter().enumerate() {
                if !out.contains(&i) && parts.iter().any(|p| selector_matches(self.cx.dom, *n, p)) {
                    out.push(i);
                }
            }
        }
        out
    }

    fn tween(&mut self, tl: Option<usize>, method: &str, args: &[Arg], call: Span, problems: &mut Problems) {
        let vars = |i: usize| match args.get(i) {
            Some(Arg { value: Value::Obj(v), .. }) => Some(v),
            _ => None,
        };
        let two = method == "fromTo";
        let (Some(target), Some(first)) = (args.first(), vars(1)) else {
            return problems.push((format!("{method}() needs a target and literal vars"), call));
        };
        let Some(control) = (if two { vars(2) } else { Some(first) }) else {
            return problems.push((format!("{method}() needs literal vars"), call));
        };
        let layers = self.targets(target, problems);
        let empty = Vars::new();
        let inherited = tl.map_or(&empty, |t| &self.timelines[t].defaults);
        let find = |name: &str| {
            let own = control.iter().rev().chain(inherited).chain(&self.defaults);
            own.into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
        };
        let mut num = |name: &str, default: f64| match find(name) {
            None => default,
            Some(Arg { value: Value::Num(v), .. }) => v.clamp(-MAX_TIME, MAX_TIME),
            Some(arg) => {
                problems.push((format!("{name} is not a literal number"), arg.span));
                default
            }
        };
        let set = method == "set";
        let duration = if set { 0.0 } else { num("duration", 0.5).max(0.0) };
        let delay = num("delay", 0.0);
        let repeat = if set { 0.0 } else { num("repeat", 0.0) };
        let pause = num("repeatDelay", 0.0).max(0.0);
        let mut ease = None;
        if let Some(arg) = find("ease").filter(|_| !set) {
            ease = if let Value::Str(s) = &arg.value { parse_ease(s) } else { None };
            if ease.is_none() {
                problems.push(("Ease is not supported; using power1.out".to_owned(), arg.span));
            }
        }
        let ease = ease.or_else(|| parse_ease("power1.out")).unwrap_or_else(|| single(Curve::Linear));
        let yoyo = matches!(find("yoyo"), Some(Arg { value: Value::Bool(true), .. }));
        let mut iterations = 1;
        if repeat < 0.0 {
            problems.push(("Infinite repeat is played once".to_owned(), find("repeat").map_or(call, |a| a.span)));
        } else {
            iterations = repeat as usize + 1;
            if iterations > MAX_ITERATIONS {
                problems.push((format!("Repeat is limited to {MAX_ITERATIONS} iterations"), find("repeat").map_or(call, |a| a.span)));
                iterations = MAX_ITERATIONS;
            }
        }
        let gaps = layers.len().saturating_sub(1) as f64;
        let stagger = match find("stagger") {
            None => 0.0,
            Some(Arg { value: Value::Num(v), .. }) => v.clamp(-MAX_TIME, MAX_TIME),
            Some(arg) => {
                let each = match &arg.value {
                    Value::Obj(o) => match o.as_slice() {
                        [(k, Arg { value: Value::Num(v), .. })] if k == "each" => Some(*v),
                        [(k, Arg { value: Value::Num(v), .. })] if k == "amount" => Some(v / gaps.max(1.0)),
                        _ => None,
                    },
                    _ => None,
                };
                if each.is_none() {
                    problems.push(("stagger is not a literal number".to_owned(), arg.span));
                }
                each.unwrap_or(0.0).clamp(-MAX_TIME, MAX_TIME)
            }
        };
        let render = !matches!(find("immediateRender"), Some(Arg { value: Value::Bool(false), .. }));

        let position = args.get(if two { 3 } else { 2 });
        let (start, offset) = match tl {
            None => (delay.max(0.0), 0.0),
            Some(t) => {
                let tl = &mut self.timelines[t];
                let Some(at) = tl.position(position) else {
                    return problems.push((format!("{method}() position is not a literal"), position.map_or(call, |a| a.span)));
                };
                ((at + delay).max(0.0), tl.offset)
            }
        };
        let span = stagger.abs() * gaps;
        let cycle = duration + span + pause;
        if let Some(t) = tl {
            let end = start + cycle * iterations as f64 - pause;
            let tl = &mut self.timelines[t];
            tl.previous = (start, end);
            tl.end = tl.end.max(end);
        }

        let mut ends: BTreeMap<&'static str, (Option<End>, Option<End>)> = BTreeMap::new();
        let sides = if two { vec![(first, true), (control, false)] } else { vec![(first, method == "from")] };
        for (vars, is_from) in sides {
            for (name, arg) in vars.iter().filter(|(k, _)| !is_control(k)) {
                let Some(names) = properties(name) else {
                    problems.push((format!("{name} is not converted"), arg.span));
                    continue;
                };
                let Some(end) = endpoint(name, &arg.value) else {
                    problems.push((format!("{name} is not a literal value"), arg.span));
                    continue;
                };
                for p in names {
                    let slot = ends.entry(p).or_default();
                    if is_from { slot.0 = Some(end) } else { slot.1 = Some(end) }
                }
            }
        }
        for (i, layer) in layers.into_iter().enumerate() {
            let shift = if stagger < 0.0 { stagger.mul_add(i as f64, span) } else { stagger * i as f64 };
            let runs: Vec<(f64, bool)> = (0..iterations)
                .map(|k| {
                    let back = yoyo && k % 2 == 1;
                    (offset + start + cycle * k as f64 + if back { span - shift } else { shift }, back)
                })
                .collect();
            self.tweens.extend(ends.iter().map(|(&property, &(from, to))| Tween {
                layer, property, from, to, immediate: from.is_some() && render, duration,
                ease: ease.clone(), runs: runs.clone(),
            }));
        }
    }
}

/// Literal entries of a vars object; the others are reported.
fn literals(arg: Option<&Arg>, problems: &mut Problems) -> Vars {
    match arg {
        None => Vars::new(),
        Some(Arg { value: Value::Obj(vars), .. }) => {
            let mut vars = vars.clone();
            vars.retain(|(k, a)| {
                let bad = matches!(a.value, Value::Other) && !k.starts_with("on");
                if bad {
                    problems.push((format!("{k} is not a literal"), a.span));
                }
                !matches!(a.value, Value::Other)
            });
            vars
        }
        Some(arg) => {
            problems.push(("Vars are not a literal object".to_owned(), arg.span));
            Vars::new()
        }
    }
}

// ---- Output ----

/// `(static dialect value, dialect value of GSAP's zero)`.
fn base(cx: &Context, layer: usize, e: &HfElement, property: &str) -> (f64, f64) {
    let translation = |axis: usize| {
        let n = cx.layers[layer].0;
        cx.layout(n, &cx.computed(n)).px[axis]
    };
    match property {
        // `rect` includes the CSS px translate that GSAP's x/y replaces; a % translate stays.
        "x" => (e.rect.x, e.rect.x - translation(0)),
        "y" => (e.rect.y, e.rect.y - translation(1)),
        "z" => {
            let css = cx.computed(cx.layers[layer].0);
            let fns = transform_fns(css.get("transform").map_or("", String::as_str));
            let z: f64 = fns.iter().filter(|f| f.0 == "translateZ").filter_map(|f| number(f.1)).sum();
            (e.pos_z, e.pos_z - z)
        }
        "scale_x" => (e.style.scale_x.unwrap_or(1.0), 0.0),
        "scale_y" => (e.style.scale_y.unwrap_or(1.0), 0.0),
        "rotation" => (e.style.rotation.unwrap_or(0.0), 0.0),
        "rotation_x" => (e.rot_xyz[0], 0.0),
        "rotation_y" => (e.rot_xyz[1], 0.0),
        _ => (e.style.opacity.unwrap_or(1.0), 0.0),
    }
}

/// Adds the GSAP animation of every inline script to `elements` (parallel to `cx.layers`).
/// Keys already present come from `data-keyframes` and replace GSAP's for the same property.
pub(super) fn merge(cx: &Context, elements: &mut [HfElement], out: &mut Vec<HfDiagnostic>) {
    let mut reader =
        Reader { cx, timelines: Vec::new(), names: BTreeMap::new(), defaults: Vars::new(), tweens: Vec::new() };
    for (_, n) in cx.dom.elements().filter(|(_, n)| n.tag == "script") {
        if n.value("type").is_none_or(|t| t.is_empty() || t == "module" || t.ends_with("javascript")) {
            reader.script(cx.dom.slice(n.inner), n.inner.0, out);
        }
    }
    let mut tweens = reader.tweens;
    let start = |t: &Tween| t.runs.first().map_or(0.0, |r| r.0);
    tweens.sort_by(|a, b| start(a).total_cmp(&start(b)));

    let mut tracks: BTreeMap<(usize, &'static str), (Track, f64)> = BTreeMap::new();
    for tween in &tweens {
        let Some(e) = elements.get(tween.layer) else { continue };
        let (track, zero) = tracks.entry((tween.layer, tween.property)).or_insert_with(|| {
            let (rest, zero) = base(cx, tween.layer, e, tween.property);
            (Track { rest, start: e.start, keys: Vec::new() }, zero)
        });
        track.cut(start(tween));
        let current = track.current();
        let resolve = |end: Option<End>, relative_to: f64| match end {
            None => current,
            Some(End::Absolute(v)) => v + *zero,
            Some(End::Relative(v)) => v + relative_to,
        };
        let limit = |v: f64| if tween.property == "opacity" { v.clamp(0.0, 1.0) } else { v };
        let from = limit(resolve(tween.from, current));
        let to = limit(resolve(tween.to, from));
        let back = reversed(&tween.ease);
        for (at, reverse) in &tween.runs {
            let (a, b, ease) = if *reverse { (to, from, &back) } else { (from, to, &tween.ease) };
            track.segment(*at, tween.duration, a, b, ease, tween.immediate);
        }
    }

    for (i, e) in elements.iter_mut().enumerate() {
        let authored: BTreeSet<String> = e.keyframes.iter().map(|k| k.property.clone()).collect();
        let free = |p: &str| !authored.contains(p) && !(p.starts_with("scale_") && authored.contains("scale"));
        let mut own: Vec<(&str, Vec<Key>)> = tracks
            .range((i, "")..(i + 1, ""))
            .filter(|((_, p), _)| free(p))
            .map(|((_, p), (track, _))| (*p, track.keys.clone()))
            .collect();
        let find = |p: &str| own.iter().position(|o| o.0 == p);
        if let (Some(x), Some(y)) = (find("scale_x"), find("scale_y"))
            && own[x].1 == own[y].1
        {
            own[x].0 = "scale";
            own.remove(y);
        }
        for (property, keys) in own {
            e.keyframes.extend(keys.iter().map(|k| HfKeyframeSpec {
                property: property.to_owned(),
                time: round(k.t, 1e6),
                value: round(k.v, 1e6).into(),
                easing: match k.curve {
                    Curve::Linear => "linear".to_owned(),
                    Curve::Hold => "hold".to_owned(),
                    Curve::Bezier(c) => {
                        let [a, b, c, d] = c.map(|v| round(v, 1e4));
                        format!("cubic-bezier({a},{b},{c},{d})")
                    }
                },
            }));
        }
    }
}

fn round(v: f64, scale: f64) -> f64 {
    (v * scale).round() / scale
}

#[cfg(test)]
mod tests {
    use crate::bridge::parse_html;
    use hyperframes_bridge::api::{CompositionDocument, HfKeyframeSpec};

    const DEMO: &str = include_str!("../../../web-studio/src/demos/launch-intro.html");

    fn html(script: &str) -> String {
        format!(
            r##"<div id="stage" data-composition-id="c" data-width="1000" data-height="500" data-duration="10">
<div id="a" class="box" style="left:100px;top:50px;width:10px;height:10px;background:#fff;transform:translate(5px,0)"></div>
<div id="b" class="box" style="left:0;top:0;width:10px;height:10px;background:#fff"></div>
<div id="k" style="left:0;top:0;width:10px;height:10px;background:#fff" data-keyframes='[{{"property":"x","time":0,"value":7}}]'></div>
</div><script>{script}</script>"##
        )
    }

    fn doc(script: &str) -> CompositionDocument {
        parse_html(&html(script)).unwrap()
    }

    fn keys(d: &CompositionDocument, id: &str, property: &str) -> Vec<(f64, f64)> {
        let e = d.elements.iter().find(|e| e.id == id).unwrap();
        e.keyframes.iter().filter(|k| k.property == property).map(|k| (k.time, k.value.as_f64().unwrap())).collect()
    }

    fn clean(script: &str) -> CompositionDocument {
        let d = doc(script);
        assert!(d.diagnostics.is_empty(), "{:?}", d.diagnostics);
        d
    }

    #[test]
    fn demo_converts_without_diagnostics() {
        let d = parse_html(DEMO).unwrap();
        assert!(d.diagnostics.is_empty(), "{:?}", d.diagnostics);
        assert_eq!(keys(&d, "underline", "scale_x"), [(0.4, 0.08), (1.6, 1.0)]);
        assert_eq!(keys(&d, "subline", "opacity"), [(1.4, 0.15), (2.3, 1.0)]);
        assert_eq!(keys(&d, "cta", "opacity"), [(2.6, 0.0), (3.2, 1.0)]);
        let e = d.elements.iter().find(|e| e.id == "underline").unwrap();
        assert_eq!(e.keyframes[0].easing, "cubic-bezier(0.25,1,0.5,1)");
    }

    #[test]
    fn positions_and_labels() {
        for (position, start) in [
            ("", 3.0), (", 0.5", 0.5), (", '+=1'", 4.0), (", '-=1'", 2.0), (", '<'", 2.0), (", '>'", 3.0),
            (", '<0.25'", 2.25), (", '>-0.5'", 2.5), (", 'mid'", 1.5), (", 'mid+=0.2'", 1.7), (", 'new'", 3.0),
        ] {
            let d = clean(&format!(
                "const q = gsap.timeline(); q.addLabel('mid', 1.5).set('#k', {{y: 1}}, 0).to('#b', {{y: 1, duration: 1}}, 2);
                 q.to('#a', {{opacity: 0}}{position});"
            ));
            assert_eq!(keys(&d, "a", "opacity"), [(start, 1.0), (start + 0.5, 0.0)], "{position}");
        }
    }

    #[test]
    fn offsets_replace_the_css_translate() {
        let d = clean("gsap.to('#a', {x: 20, y: '+=20', duration: 1, delay: 1}); gsap.from('#b', {x: -30, duration: 1, delay: 2})");
        assert_eq!(keys(&d, "a", "x"), [(1.0, 105.0), (2.0, 120.0)]);
        assert_eq!(keys(&d, "a", "y"), [(1.0, 50.0), (2.0, 70.0)]);
        // The first key holds backwards, which is GSAP's immediateRender.
        assert_eq!(keys(&d, "b", "x"), [(2.0, -30.0), (3.0, 0.0)]);
    }

    #[test]
    fn gaps_stay_constant() {
        let d = clean(
            "var tl = gsap.timeline({defaults: {ease: 'none', duration: 1}});
             tl.from('#a', {opacity: 0}, 0).to('#a', {opacity: 0}, 3); tl.set('#b', {opacity: 0.5}, 2).set('#b', {opacity: 1}, 4);",
        );
        let ease = |id: &str| {
            let e = d.elements.iter().find(|e| e.id == id).unwrap();
            e.keyframes.iter().map(|k: &HfKeyframeSpec| k.easing.clone()).collect::<Vec<_>>()
        };
        assert_eq!(keys(&d, "a", "opacity"), [(0.0, 0.0), (1.0, 1.0), (3.0, 1.0), (4.0, 0.0)]);
        assert_eq!(ease("a"), ["linear", "hold", "linear", "linear"]);
        assert_eq!(keys(&d, "b", "opacity"), [(0.0, 1.0), (2.0, 0.5), (4.0, 1.0)]);
        assert_eq!(ease("b"), ["hold", "hold", "linear"]);
    }

    #[test]
    fn overlap_starts_from_the_running_value() {
        let d = clean("let t = gsap.timeline(); t.to('#b', {x: 100, duration: 2, ease: 'none'}, 0).to('#b', {x: 0, duration: 1}, 1)");
        assert_eq!(keys(&d, "b", "x"), [(0.0, 0.0), (1.0, 50.0), (2.0, 0.0)]);
    }

    #[test]
    fn stagger_repeat_and_scale() {
        let d = clean(
            "gsap.to('.box', {scale: 2, duration: 1, stagger: 0.5}); gsap.to(['#a', '#b'], {rotation: 90, duration: 1, repeat: 2, yoyo: true});
             gsap.to('#k', {opacity: 0, duration: 1, repeat: 1})",
        );
        assert_eq!(keys(&d, "a", "scale"), [(0.0, 1.0), (1.0, 2.0)]);
        assert_eq!(keys(&d, "b", "scale"), [(0.5, 1.0), (1.5, 2.0)]);
        assert_eq!(keys(&d, "b", "rotation"), [(0.0, 0.0), (1.0, 90.0), (2.0, 0.0), (3.0, 90.0)]);
        assert_eq!(keys(&d, "k", "opacity"), [(0.0, 1.0), (0.999, 0.0), (1.0, 1.0), (2.0, 0.0)]);
    }

    #[test]
    fn data_keyframes_win_per_property() {
        let d = clean("gsap.to('#k', {x: 50, y: 50})");
        assert_eq!(keys(&d, "k", "x"), [(0.0, 7.0)]);
        assert_eq!(keys(&d, "k", "y").len(), 2);
    }

    #[test]
    fn sampled_eases_end_on_target() {
        for ease in ["elastic.out(1,0.3)", "elastic.in", "elastic.inOut", "bounce.out", "bounce.in", "bounce.inOut"] {
            let d = clean(&format!("gsap.to('#b', {{x: 100, duration: 1, ease: '{ease}'}})"));
            let k = keys(&d, "b", "x");
            assert!((7..=11).contains(&k.len()), "{ease}: {}", k.len());
            assert!(k.windows(2).all(|w| w[0].0 < w[1].0), "{ease}: {k:?}");
            assert_eq!((k[0], k[k.len() - 1]), ((0.0, 0.0), (1.0, 100.0)), "{ease}");
        }
    }

    #[test]
    fn non_literals_are_one_info_with_the_span() {
        let script = "// gsap.to('#a', {x: 1})\nconst s = \"gsap.to('#a', {x: 1})\", r = /['\"]/;\ngsap.to('#a', {x: () => f(1, 2), opacity: 0, xPercent: -50});";
        let d = doc(script);
        assert_eq!(d.diagnostics.len(), 1, "{:?}", d.diagnostics);
        let (a, b) = d.diagnostics[0].span.unwrap();
        assert_eq!(&d.raw_html[a..b], "() => f(1, 2)");
        assert_eq!(keys(&d, "a", "opacity").len(), 2);
        assert!(keys(&d, "a", "x").is_empty());
    }

    #[test]
    fn truncated_scripts_never_panic() {
        let script = "/* é */ const tl = gsap.timeline({defaults: {ease: 'back.out(1.7)'}, delay: 1e0});
            tl.fromTo([\"#a\", `.box`], {x: '-=2é'}, {x: 0x1, ...o, f() {}, stagger: {each: -.1}, repeat: 3, yoyo: true}, 'l+=0.2').add(/a[/]\\/é/, '<');";
        for (i, _) in script.char_indices() {
            doc(&script[..i]);
        }
        doc(script);
        let body = DEMO.find("<script>").unwrap();
        for (i, _) in DEMO.char_indices().filter(|c| c.0 >= body) {
            let _ = parse_html(&DEMO[..i]);
        }
    }
}
