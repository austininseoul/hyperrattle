//! Inline `<svg>` -> native RattleFX vector shape items.
use std::collections::HashMap;

use rattlefx_engine::model::{
    BezierPath, BezierVertex, BlendMode, FillRule, GradientKind, GradientStop, LineCap, LineJoin,
    PropValue, Property, ShapeItem, ShapeTransform,
};

use crate::css::Rgba;
use crate::css::color::parse_color;

/// `[a, b, c, d, e, f]` as in SVG `matrix()`.
pub type Affine = [f64; 6];

const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 20_000;
const MAX_VERTICES: usize = 200_000;
const KAPPA: f64 = 0.552_284_749_830_793_6;

#[derive(Clone, Debug, PartialEq)]
pub struct SvgText {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub font_family: String,
    pub font_size: f64,
    pub font_weight: u32,
    pub italic: bool,
    pub letter_spacing: f64,
    /// `start | middle | end`.
    pub anchor: String,
    pub fill: Rgba,
    /// `dominant-baseline`, or `""`.
    pub baseline: String,
    /// Continues right after the previous run instead of positioning itself.
    pub flows: bool,
}

/// A graphic element or group. `transform` is relative to the parent node.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgNode {
    /// `data-hf-key` attribute, or `""`.
    pub key: String,
    pub tag: String,
    pub transform: Affine,
    /// Authored transform before `transform-origin` is applied.
    pub local: Affine,
    /// Actual path length over `pathLength`.
    pub dash_scale: f64,
    pub opacity: f64,
    /// Fill / stroke / path items in this node's user space (empty for groups and text).
    pub items: Vec<ShapeItem>,
    /// User-space bounds `[min_x, min_y, max_x, max_y]` of own geometry.
    pub bounds: Option<[f64; 4]>,
    pub text: Option<SvgText>,
    pub children: Vec<SvgNode>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SvgScene {
    pub view_box: [f64; 4],
    /// Maps viewBox user space to a `width x height` box whose origin is the svg's top-left.
    pub root_transform: Affine,
    pub root: SvgNode,
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// Tolerant XML reader
// ---------------------------------------------------------------------------

enum Child {
    El(usize),
    Text(String),
}

#[derive(Default)]
struct El {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Child>,
}

impl El {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn href(&self) -> Option<&str> {
        self.attr("href").or_else(|| self.attr("xlink:href")).and_then(|h| h.trim().strip_prefix('#'))
    }
}

fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((head, tail)) = rest.split_once('&') {
        out.push_str(head);
        let entity = tail.split_once(';').filter(|(name, _)| name.len() <= 10);
        let ch = entity.and_then(|(name, after)| {
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => n.parse().ok(),
                })
                .and_then(char::from_u32),
            };
            c.map(|c| (c, after))
        });
        match ch {
            Some((c, after)) => {
                out.push(c);
                rest = after;
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Element arena; index 0 is a synthetic document element.
fn read_xml(src: &str) -> Vec<El> {
    let mut els = vec![El::default()];
    let mut stack = vec![0usize];
    let mut rest = src;
    let push_text = |els: &mut Vec<El>, at: usize, text: String| {
        if let Some(el) = els.get_mut(at) {
            el.children.push(Child::Text(text));
        }
    };
    while !rest.is_empty() {
        let top = stack.last().copied().unwrap_or(0);
        let Some(lt) = rest.find('<') else {
            push_text(&mut els, top, decode(rest));
            break;
        };
        let (text, tail) = rest.split_at(lt);
        if !text.is_empty() {
            push_text(&mut els, top, decode(text));
        }
        if let Some(t) = tail.strip_prefix("<!--") {
            rest = t.split_once("-->").map_or("", |x| x.1);
        } else if let Some(t) = tail.strip_prefix("<![CDATA[") {
            let (data, after) = t.split_once("]]>").unwrap_or((t, ""));
            push_text(&mut els, top, data.to_string());
            rest = after;
        } else if tail.starts_with("<!") || tail.starts_with("<?") {
            rest = tail.split_once('>').map_or("", |x| x.1);
        } else if let Some(t) = tail.strip_prefix("</") {
            let (name, after) = t.split_once('>').unwrap_or((t, ""));
            let name = name.trim();
            if let Some(pos) = stack.iter().rposition(|&i| els.get(i).is_some_and(|e| e.tag.eq_ignore_ascii_case(name))) {
                stack.truncate(pos.max(1));
            }
            rest = after;
        } else {
            let body = tail.get(1..).unwrap_or("");
            let name_end = body.find(|c: char| c.is_whitespace() || c == '/' || c == '>').unwrap_or(body.len());
            let (name, mut t) = body.split_at(name_end);
            if name.is_empty() {
                push_text(&mut els, top, "<".to_string());
                rest = body;
                continue;
            }
            let mut el = El { tag: name.to_string(), ..El::default() };
            let mut self_closing = false;
            loop {
                t = t.trim_start();
                if let Some(a) = t.strip_prefix("/>") {
                    self_closing = true;
                    t = a;
                    break;
                }
                if let Some(a) = t.strip_prefix('>') {
                    t = a;
                    break;
                }
                if let Some(a) = t.strip_prefix('/') {
                    t = a;
                    continue;
                }
                if t.is_empty() {
                    break;
                }
                let first = t.chars().next().map_or(1, char::len_utf8);
                let end = t
                    .get(first..)
                    .and_then(|s| s.find(|c: char| c.is_whitespace() || matches!(c, '=' | '/' | '>')))
                    .map_or(t.len(), |i| i + first);
                let (key, after) = t.split_at(end);
                t = after.trim_start();
                let mut value = "";
                if let Some(v) = t.strip_prefix('=') {
                    let v = v.trim_start();
                    if let Some(q) = v.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                        let v = v.get(1..).unwrap_or("");
                        (value, t) = v.split_once(q).unwrap_or((v, ""));
                    } else {
                        let end = v.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(v.len());
                        (value, t) = v.split_at(end);
                    }
                }
                el.attrs.push((key.to_string(), decode(value)));
            }
            rest = t;
            if els.len() >= MAX_NODES {
                break;
            }
            let id = els.len();
            els.push(el);
            if let Some(parent) = els.get_mut(top) {
                parent.children.push(Child::El(id));
            }
            if !self_closing && stack.len() < 256 {
                stack.push(id);
            }
        }
    }
    els
}

// ---------------------------------------------------------------------------
// Numbers, lengths, transforms
// ---------------------------------------------------------------------------

struct Scan<'a>(&'a str);

impl Scan<'_> {
    fn skip(&mut self) {
        self.0 = self.0.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    }
    fn number(&mut self) -> Option<f64> {
        self.skip();
        let b = self.0.as_bytes();
        let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
        let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
        while digit(i) {
            i += 1;
        }
        if b.get(i) == Some(&b'.') {
            i += 1;
            while digit(i) {
                i += 1;
            }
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
        let (num, rest) = self.0.split_at_checked(i)?;
        let v: f64 = num.parse().ok().filter(|v: &f64| v.is_finite())?;
        self.0 = rest;
        Some(v)
    }
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let v = match self.0.as_bytes().first() {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return None,
        };
        self.0 = self.0.get(1..)?;
        Some(v)
    }
}

pub(crate) fn numbers(s: &str) -> Vec<f64> {
    let mut sc = Scan(s);
    std::iter::from_fn(|| sc.number()).collect()
}

/// Length with unit; percentages resolve against `base`, `em` against `font`.
fn length(s: &str, base: f64, font: f64) -> Option<f64> {
    let mut sc = Scan(s.trim());
    let v = sc.number()?;
    Some(match sc.0.trim() {
        "%" => v * base / 100.0,
        "em" => v * font,
        "rem" => v * 16.0,
        "pt" => v * 4.0 / 3.0,
        "pc" => v * 16.0,
        "in" => v * 96.0,
        "cm" => v * 96.0 / 2.54,
        "mm" => v * 96.0 / 25.4,
        _ => v,
    })
}

pub(crate) fn mul(m: Affine, n: Affine) -> Affine {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

pub(crate) fn apply(m: Affine, p: [f64; 2]) -> [f64; 2] {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}

fn invert(m: Affine) -> Option<Affine> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let [a, b, c, d] = [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det];
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

fn translate(x: f64, y: f64) -> Affine {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

/// Parses the `transform` attribute or CSS property (functions compose left to right).
fn parse_transform(s: &str) -> Affine {
    let mut m = IDENTITY;
    for part in s.split_inclusive(')') {
        let Some((name, args)) = part.trim().trim_end_matches(')').split_once('(') else { continue };
        let name = name.trim_matches(|c: char| c.is_whitespace() || c == ',').to_ascii_lowercase();
        let mut sc = Scan(args);
        let mut v = Vec::new();
        while let Some(mut n) = sc.number() {
            for (unit, factor) in [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f64::consts::PI), ("turn", 360.0), ("px", 1.0)] {
                if let Some(rest) = sc.0.strip_prefix(unit) {
                    sc.0 = rest;
                    n *= factor;
                    break;
                }
            }
            v.push(n);
        }
        let at = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
        let tan = |deg: f64| deg.to_radians().tan();
        let f = match name.as_str() {
            "matrix" => match v[..] {
                [a, b, c, d, e, f] => [a, b, c, d, e, f],
                _ => continue,
            },
            "translate" | "translate3d" => translate(at(0, 0.0), at(1, 0.0)),
            "translatex" => translate(at(0, 0.0), 0.0),
            "translatey" => translate(0.0, at(0, 0.0)),
            "scale" | "scale3d" => [at(0, 1.0), 0.0, 0.0, at(1, at(0, 1.0)), 0.0, 0.0],
            "scalex" => [at(0, 1.0), 0.0, 0.0, 1.0, 0.0, 0.0],
            "scaley" => [1.0, 0.0, 0.0, at(0, 1.0), 0.0, 0.0],
            "rotate" | "rotatez" => {
                let (s, c) = at(0, 0.0).to_radians().sin_cos();
                let (cx, cy) = (at(1, 0.0), at(2, 0.0));
                mul(translate(cx, cy), mul([c, s, -s, c, 0.0, 0.0], translate(-cx, -cy)))
            }
            "skew" => [1.0, tan(at(1, 0.0)), tan(at(0, 0.0)), 1.0, 0.0, 0.0],
            "skewx" => [1.0, 0.0, tan(at(0, 0.0)), 1.0, 0.0, 0.0],
            "skewy" => [1.0, tan(at(0, 0.0)), 0.0, 1.0, 0.0, 0.0],
            _ => continue,
        };
        m = mul(m, f);
    }
    m
}

/// Decomposes into the engine's `T * R * SkewX * S` order. Returns
/// `(tx, ty, rot_deg, sx, sy, skew_deg)`; scales are factors (1.0 = 100 %).
pub fn affine_decompose(m: &Affine) -> (f64, f64, f64, f64, f64, f64) {
    let [a, b, c, d, tx, ty] = *m;
    let sx = a.hypot(b);
    if sx < 1e-12 {
        let sy = c.hypot(d);
        let rot = if sy < 1e-12 { 0.0 } else { (-c).atan2(d).to_degrees() };
        return (tx, ty, rot, 0.0, sy, 0.0);
    }
    let sy = (a * d - b * c) / sx;
    // The engine shears with x' = x - tan(skew) * y.
    let skew = if sy.abs() < 1e-12 { 0.0 } else { (-(a * c + b * d) / (sx * sy)).atan().to_degrees() };
    (tx, ty, b.atan2(a).to_degrees(), sx, sy, skew)
}

/// viewBox -> viewport mapping under `preserveAspectRatio`.
fn view_box_transform(vb: [f64; 4], w: f64, h: f64, par: &str) -> Affine {
    let [x, y, vw, vh] = vb;
    if vw <= 0.0 || vh <= 0.0 {
        return IDENTITY;
    }
    let (mut sx, mut sy) = (w / vw, h / vh);
    let mut words = par.split_whitespace().filter(|w| *w != "defer");
    let align = words.next().unwrap_or("xMidYMid");
    let (mut dx, mut dy) = (0.0, 0.0);
    if align != "none" {
        let s = if words.next() == Some("slice") { sx.max(sy) } else { sx.min(sy) };
        (sx, sy) = (s, s);
        let factor = |min: &str, max: &str| if align.contains(min) { 0.0 } else if align.contains(max) { 1.0 } else { 0.5 };
        dx = (w - vw * s) * factor("xMin", "xMax");
        dy = (h - vh * s) * factor("YMin", "YMax");
    }
    [sx, 0.0, 0.0, sy, dx - x * sx, dy - y * sy]
}

fn view_box_of(el: &El) -> Option<[f64; 4]> {
    match numbers(el.attr("viewBox")?)[..] {
        [x, y, w, h] if w > 0.0 && h > 0.0 => Some([x, y, w, h]),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Path data
// ---------------------------------------------------------------------------

type Cubic = [[f64; 2]; 4];

fn line(a: [f64; 2], b: [f64; 2]) -> Cubic {
    [a, a, b, b]
}

#[derive(Default)]
struct Sub {
    start: [f64; 2],
    segs: Vec<Cubic>,
    closed: bool,
}

fn arc(p0: [f64; 2], radii: [f64; 2], rot: f64, large: bool, sweep: bool, p1: [f64; 2], out: &mut Vec<Cubic>) {
    let [mut rx, mut ry] = [radii[0].abs(), radii[1].abs()];
    if p0 == p1 {
        return;
    }
    if rx < 1e-12 || ry < 1e-12 {
        out.push(line(p0, p1));
        return;
    }
    let (sn, cs) = rot.to_radians().sin_cos();
    let (dx, dy) = ((p0[0] - p1[0]) / 2.0, (p0[1] - p1[1]) / 2.0);
    let (x, y) = (cs * dx + sn * dy, -sn * dx + cs * dy);
    let lambda = (x / rx).powi(2) + (y / ry).powi(2);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let den = (rx * y).powi(2) + (ry * x).powi(2);
    let mut k = (((rx * ry).powi(2) - den) / den).max(0.0).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cxp, cyp) = (k * rx * y / ry, -k * ry * x / rx);
    let cx = cs * cxp - sn * cyp + (p0[0] + p1[0]) / 2.0;
    let cy = sn * cxp + cs * cyp + (p0[1] + p1[1]) / 2.0;
    let a0 = ((y - cyp) / ry).atan2((x - cxp) / rx);
    let mut da = ((-y - cyp) / ry).atan2((-x - cxp) / rx) - a0;
    if sweep && da < 0.0 {
        da += std::f64::consts::TAU;
    } else if !sweep && da > 0.0 {
        da -= std::f64::consts::TAU;
    }
    let n = (da.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().clamp(1.0, 4.0);
    let step = da / n;
    let t = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |a: f64| [cx + rx * a.cos() * cs - ry * a.sin() * sn, cy + rx * a.cos() * sn + ry * a.sin() * cs];
    let tangent = |a: f64| [-rx * a.sin() * cs - ry * a.cos() * sn, -rx * a.sin() * sn + ry * a.cos() * cs];
    let mut prev = p0;
    for i in 0..n as usize {
        let (u, v) = (a0 + step * i as f64, a0 + step * (i + 1) as f64);
        let end = if i + 1 == n as usize { p1 } else { point(v) };
        let (du, dv) = (tangent(u), tangent(v));
        out.push([prev, [prev[0] + t * du[0], prev[1] + t * du[1]], [end[0] - t * dv[0], end[1] - t * dv[1]], end]);
        prev = end;
    }
}

/// Parses as much of `d` as is valid (SVG renders up to the first error).
fn parse_path(d: &str) -> (Vec<Sub>, Option<String>) {
    let mut subs: Vec<Sub> = Vec::new();
    let mut sc = Scan(d);
    let (mut cur, mut start) = ([0.0; 2], [0.0; 2]);
    let (mut cubic_ctl, mut quad_ctl): (Option<[f64; 2]>, Option<[f64; 2]>) = (None, None);
    let mut cmd = ' ';
    let mut open = false;
    let mut total = 0;
    let error = loop {
        sc.skip();
        let Some(c) = sc.0.chars().next() else { break None };
        if c.is_ascii_alphabetic() {
            sc.0 = sc.0.get(1..).unwrap_or("");
            cmd = c;
        } else if matches!(cmd, ' ' | 'z' | 'Z') {
            break Some(format!("unexpected `{c}` in path data"));
        }
        if subs.is_empty() && !matches!(cmd, 'M' | 'm') {
            break Some("path data must start with M".to_string());
        }
        let rel = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        if upper == 'Z' {
            if let Some(s) = subs.last_mut().filter(|_| open) {
                if cur != start {
                    s.segs.push(line(cur, start));
                }
                s.closed = true;
            }
            cur = start;
            open = false;
            (cubic_ctl, quad_ctl) = (None, None);
            continue;
        }
        let base = if rel { cur } else { [0.0; 2] };
        let point = |sc: &mut Scan| Some([sc.number()? + base[0], sc.number()? + base[1]]);
        let mut segs = Vec::new();
        let (mut next_cubic, mut next_quad) = (None, None);
        let reflect = |ctl: Option<[f64; 2]>| ctl.map_or(cur, |p| [2.0 * cur[0] - p[0], 2.0 * cur[1] - p[1]]);
        let quad = |c: [f64; 2], end: [f64; 2]| {
            let mix = |p: [f64; 2]| [p[0] + 2.0 / 3.0 * (c[0] - p[0]), p[1] + 2.0 / 3.0 * (c[1] - p[1])];
            [cur, mix(cur), mix(end), end]
        };
        let end = (|| {
            Some(match upper {
                'M' | 'L' => {
                    let p = point(&mut sc)?;
                    if upper == 'L' {
                        segs.push(line(cur, p));
                    }
                    p
                }
                'H' => {
                    let p = [sc.number()? + base[0], cur[1]];
                    segs.push(line(cur, p));
                    p
                }
                'V' => {
                    let p = [cur[0], sc.number()? + base[1]];
                    segs.push(line(cur, p));
                    p
                }
                'C' | 'S' => {
                    let c1 = if upper == 'C' { point(&mut sc)? } else { reflect(cubic_ctl) };
                    let c2 = point(&mut sc)?;
                    let p = point(&mut sc)?;
                    segs.push([cur, c1, c2, p]);
                    next_cubic = Some(c2);
                    p
                }
                'Q' | 'T' => {
                    let c = if upper == 'Q' { point(&mut sc)? } else { reflect(quad_ctl) };
                    let p = point(&mut sc)?;
                    segs.push(quad(c, p));
                    next_quad = Some(c);
                    p
                }
                'A' => {
                    let radii = [sc.number()?, sc.number()?];
                    let rot = sc.number()?;
                    let (large, sweep) = (sc.flag()?, sc.flag()?);
                    let p = point(&mut sc)?;
                    arc(cur, radii, rot, large, sweep, p, &mut segs);
                    p
                }
                _ => return None,
            })
        })();
        let Some(end) = end else { break Some(format!("bad `{cmd}` command in path data")) };
        total += segs.len() + 1;
        if total > MAX_VERTICES {
            break Some("path data too large".to_string());
        }
        if upper == 'M' {
            subs.push(Sub { start: end, ..Sub::default() });
            start = end;
            open = true;
            cmd = if rel { 'l' } else { 'L' };
        } else {
            if !open {
                subs.push(Sub { start: cur, ..Sub::default() });
                open = true;
            }
            if let Some(s) = subs.last_mut() {
                s.segs.append(&mut segs);
            }
        }
        cur = end;
        (cubic_ctl, quad_ctl) = (next_cubic, next_quad);
    };
    (subs, error)
}

fn cubic_at(c: &Cubic, t: f64) -> [f64; 2] {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    std::array::from_fn(|k| w[0] * c[0][k] + w[1] * c[1][k] + w[2] * c[2][k] + w[3] * c[3][k])
}

fn cubic_derivative(c: &Cubic, t: f64) -> [f64; 2] {
    let u = 1.0 - t;
    std::array::from_fn(|k| {
        3.0 * (u * u * (c[1][k] - c[0][k]) + 2.0 * u * t * (c[2][k] - c[1][k]) + t * t * (c[3][k] - c[2][k]))
    })
}

/// The engine flattens curves with a 0.4 user-unit tolerance before transforming them, so curves
/// that will be magnified are split into pieces short enough to stay smooth on screen.
fn pieces(c: &Cubic, scale: f64) -> usize {
    if scale <= 1.5 {
        return 1;
    }
    let (dx, dy) = (c[3][0] - c[0][0], c[3][1] - c[0][1]);
    let len = dx.hypot(dy);
    let dist = |p: [f64; 2]| {
        if len < 1e-9 {
            (p[0] - c[0][0]).hypot(p[1] - c[0][1])
        } else {
            ((p[0] - c[0][0]) * dy - (p[1] - c[0][1]) * dx).abs() / len
        }
    };
    let dev = dist(c[1]).max(dist(c[2])) * scale;
    (dev / 0.3).sqrt().ceil().clamp(1.0, 32.0) as usize
}

fn to_bezier(sub: &Sub, scale: f64) -> BezierPath {
    let mut vertices = vec![BezierVertex::corner(sub.start[0], sub.start[1])];
    for c in &sub.segs {
        let n = pieces(c, scale);
        let h = 1.0 / n as f64;
        for i in 0..n {
            let (t0, t1) = (i as f64 * h, (i + 1) as f64 * h);
            let (out, inn, end) = if n == 1 {
                ([c[1][0] - c[0][0], c[1][1] - c[0][1]], [c[2][0] - c[3][0], c[2][1] - c[3][1]], c[3])
            } else {
                let (a, b) = (cubic_derivative(c, t0), cubic_derivative(c, t1));
                ([a[0] * h / 3.0, a[1] * h / 3.0], [-b[0] * h / 3.0, -b[1] * h / 3.0], cubic_at(c, t1))
            };
            if let Some(v) = vertices.last_mut() {
                v.out_tangent = out;
            }
            vertices.push(BezierVertex::new(end, inn, [0.0, 0.0]));
        }
    }
    if sub.closed
        && vertices.len() > 1
        && let Some(last) = vertices.pop()
        && let Some(first) = vertices.first_mut()
    {
        if (last.pos[0] - first.pos[0]).hypot(last.pos[1] - first.pos[1]) < 1e-9 {
            first.in_tangent = last.in_tangent;
        } else {
            vertices.push(last);
        }
    }
    BezierPath { vertices, closed: sub.closed }
}

/// SVG path data -> engine Bezier subpaths (absolute cubic form; arcs converted).
pub fn path_to_beziers(d: &str) -> Result<Vec<BezierPath>, String> {
    match parse_path(d) {
        (_, Some(e)) => Err(e),
        (subs, None) => Ok(subs.iter().map(|s| to_bezier(s, 1.0)).collect()),
    }
}

/// Total arc length (`getTotalLength`).
pub fn path_length(d: &str) -> f64 {
    subs_length(&parse_path(d).0)
}

fn subs_length(subs: &[Sub]) -> f64 {
    // 8-point Gauss-Legendre on [0, 1], applied per half segment.
    const NODES: [(f64, f64); 4] = [
        (0.183_434_642_495_649_8, 0.362_683_783_378_362),
        (0.525_532_409_916_329, 0.313_706_645_877_887_3),
        (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
        (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
    ];
    let mut total = 0.0;
    for c in subs.iter().flat_map(|s| &s.segs) {
        for mid in [0.25, 0.75] {
            for (x, w) in NODES {
                for t in [mid - 0.25 * x, mid + 0.25 * x] {
                    let d = cubic_derivative(c, t);
                    total += 0.25 * w * d[0].hypot(d[1]);
                }
            }
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Style
// ---------------------------------------------------------------------------

struct Rule {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    specificity: usize,
    decls: Vec<(String, String)>,
}

fn declarations(s: &str) -> impl Iterator<Item = (String, String)> + '_ {
    s.split(';').filter_map(|d| {
        let (k, v) = d.split_once(':')?;
        let v = v.trim().trim_end_matches("!important").trim();
        Some((k.trim().to_ascii_lowercase(), v.to_string()))
    })
}

fn parse_rules(css: &str, rules: &mut Vec<Rule>, warnings: &mut Vec<String>) {
    let mut clean = String::new();
    let mut rest = css;
    while let Some((head, tail)) = rest.split_once("/*") {
        clean.push_str(head);
        rest = tail.split_once("*/").map_or("", |x| x.1);
    }
    clean.push_str(rest);
    for block in clean.split('}') {
        let Some((selectors, body)) = block.split_once('{') else { continue };
        for sel in selectors.split(',').map(str::trim) {
            if sel.is_empty() || sel.contains(|c: char| c.is_whitespace() || "@>+~[:".contains(c)) {
                warnings.push(format!("unsupported svg <style> selector `{sel}`"));
                continue;
            }
            let mut rule = Rule { tag: None, id: None, classes: Vec::new(), specificity: 0, decls: declarations(body).collect() };
            let mut kind = ' ';
            for part in sel.split_inclusive(['.', '#']) {
                let name = part.trim_end_matches(['.', '#']);
                if !name.is_empty() {
                    match kind {
                        '.' => (rule.classes.push(name.to_string()), rule.specificity += 100).1,
                        '#' => (rule.id = Some(name.to_string()), rule.specificity += 10_000).1,
                        _ if name != "*" => (rule.tag = Some(name.to_string()), rule.specificity += 1).1,
                        _ => {}
                    }
                }
                kind = part.chars().last().unwrap_or(' ');
            }
            rules.push(rule);
        }
    }
}

#[derive(Clone)]
enum Paint {
    None,
    Color(Rgba),
    Current,
    Url(String, Option<Rgba>),
}

#[derive(Clone)]
struct Style {
    fill: Paint,
    stroke: Paint,
    color: Rgba,
    fill_opacity: f64,
    stroke_opacity: f64,
    width: f64,
    cap: LineCap,
    join: LineJoin,
    miter: f64,
    dashes: Vec<f64>,
    dash_offset: f64,
    rule: FillRule,
    family: String,
    size: f64,
    weight: u32,
    italic: bool,
    spacing: f64,
    anchor: String,
    baseline: String,
    visible: bool,
}

fn color_value(v: &str) -> Option<Rgba> {
    if v.eq_ignore_ascii_case("transparent") { Some([0.0; 4]) } else { parse_color(v) }
}

fn paint(v: &str) -> Option<Paint> {
    if let Some(rest) = v.strip_prefix("url(") {
        let (url, fallback) = rest.split_once(')')?;
        let id = url.trim_matches(['"', '\'', ' ']).trim_start_matches('#');
        return Some(Paint::Url(id.to_string(), color_value(fallback.trim())));
    }
    match v {
        "none" => Some(Paint::None),
        _ if v.eq_ignore_ascii_case("currentcolor") => Some(Paint::Current),
        _ => color_value(v).map(Paint::Color),
    }
}

fn opacity_value(v: &str) -> Option<f64> {
    length(v, 1.0, 1.0).map(|o| o.clamp(0.0, 1.0))
}

fn inherit(parent: &Style, props: &HashMap<String, String>, diag: f64) -> Style {
    let mut s = parent.clone();
    let get = |k: &str| props.get(k).map(String::as_str).filter(|v| *v != "inherit");
    if let Some(v) = get("font-size").and_then(|v| length(v, parent.size, parent.size)) {
        s.size = v;
    }
    let size = s.size;
    let len = |v: &str| length(v, diag, size);
    if let Some(c) = get("color").and_then(color_value) {
        s.color = c;
    }
    if let Some(p) = get("fill").and_then(paint) {
        s.fill = p;
    }
    if let Some(p) = get("stroke").and_then(paint) {
        s.stroke = p;
    }
    if let Some(v) = get("fill-opacity").and_then(opacity_value) {
        s.fill_opacity = v;
    }
    if let Some(v) = get("stroke-opacity").and_then(opacity_value) {
        s.stroke_opacity = v;
    }
    if let Some(v) = get("stroke-width").and_then(len) {
        s.width = v.max(0.0);
    }
    s.cap = match get("stroke-linecap") {
        Some("butt") => LineCap::Butt,
        Some("round") => LineCap::Round,
        Some("square") => LineCap::Projecting,
        _ => s.cap,
    };
    s.join = match get("stroke-linejoin") {
        Some("miter") => LineJoin::Miter,
        Some("round") => LineJoin::Round,
        Some("bevel") => LineJoin::Bevel,
        _ => s.join,
    };
    if let Some(v) = get("stroke-miterlimit").and_then(len) {
        s.miter = v.max(1.0);
    }
    if let Some(v) = get("stroke-dasharray") {
        s.dashes = v.split([',', ' ', '\n', '\t']).filter_map(len).take(64).collect();
        if s.dashes.iter().any(|d| *d < 0.0) || s.dashes.iter().all(|d| *d == 0.0) {
            s.dashes.clear();
        }
        if s.dashes.len() % 2 == 1 {
            s.dashes.extend_from_within(..);
        }
    }
    if let Some(v) = get("stroke-dashoffset").and_then(len) {
        s.dash_offset = v;
    }
    s.rule = match get("fill-rule") {
        Some("evenodd") => FillRule::EvenOdd,
        Some("nonzero") => FillRule::NonZero,
        _ => s.rule,
    };
    if let Some(v) = get("font-family") {
        s.family = v.to_string();
    }
    if let Some(v) = get("font-weight") {
        s.weight = match v {
            "normal" => 400,
            "bold" | "bolder" => 700,
            "lighter" => 300,
            _ => v.parse().unwrap_or(s.weight),
        };
    }
    if let Some(v) = get("font-style") {
        s.italic = v != "normal";
    }
    if let Some(v) = get("letter-spacing") {
        s.spacing = len(v).unwrap_or(0.0);
    }
    if let Some(v) = get("text-anchor") {
        s.anchor = v.to_string();
    }
    if let Some(v) = get("dominant-baseline") {
        s.baseline = v.to_string();
    }
    if let Some(v) = get("visibility") {
        s.visible = v == "visible";
    }
    s
}

// ---------------------------------------------------------------------------
// Scene construction
// ---------------------------------------------------------------------------

fn next(uid: &mut u64) -> u64 {
    *uid += 1;
    *uid
}

fn prop(uid: &mut u64, name: &str, value: PropValue) -> Property {
    Property::new(next(uid), name, name, value)
}

fn scalar(uid: &mut u64, name: &str, v: f64) -> Property {
    prop(uid, name, PropValue::Scalar(v))
}

fn vec2(uid: &mut u64, name: &str, v: [f64; 2]) -> Property {
    prop(uid, name, PropValue::Vec2(v))
}

enum Geom {
    Rect { x: f64, y: f64, w: f64, h: f64, r: f64 },
    Ellipse { c: [f64; 2], r: [f64; 2] },
    Path(Vec<Sub>),
}

impl Geom {
    fn bounds(&self) -> Option<[f64; 4]> {
        match self {
            Self::Rect { x, y, w, h, .. } => Some([*x, *y, x + w, y + h]),
            Self::Ellipse { c, r } => Some([c[0] - r[0], c[1] - r[1], c[0] + r[0], c[1] + r[1]]),
            Self::Path(subs) => {
                let mut b: Option<[f64; 4]> = None;
                let points = subs.iter().flat_map(|s| {
                    std::iter::once(s.start)
                        .chain(s.segs.iter().flat_map(|c| (1..=32).map(move |i| cubic_at(c, f64::from(i) / 32.0))))
                });
                for [x, y] in points {
                    let v = b.get_or_insert([x, y, x, y]);
                    *v = [v[0].min(x), v[1].min(y), v[2].max(x), v[3].max(y)];
                }
                b
            }
        }
    }
}

/// Ellipse outline starting at 3 o'clock, clockwise, as SVG dashes it.
fn ellipse_sub(c: [f64; 2], r: [f64; 2]) -> Sub {
    let p = |x: f64, y: f64| [c[0] + x * r[0], c[1] + y * r[1]];
    let k = KAPPA;
    Sub {
        start: p(1.0, 0.0),
        segs: vec![
            [p(1.0, 0.0), p(1.0, k), p(k, 1.0), p(0.0, 1.0)],
            [p(0.0, 1.0), p(-k, 1.0), p(-1.0, k), p(-1.0, 0.0)],
            [p(-1.0, 0.0), p(-1.0, -k), p(-k, -1.0), p(0.0, -1.0)],
            [p(0.0, -1.0), p(k, -1.0), p(1.0, -k), p(1.0, 0.0)],
        ],
        closed: true,
    }
}

fn rounded_rect_sub(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Sub {
    let (r, b) = (x + w, y + h);
    let (kx, ky) = (rx * (1.0 - KAPPA), ry * (1.0 - KAPPA));
    Sub {
        start: [x + rx, y],
        segs: vec![
            line([x + rx, y], [r - rx, y]),
            [[r - rx, y], [r - kx, y], [r, y + ky], [r, y + ry]],
            line([r, y + ry], [r, b - ry]),
            [[r, b - ry], [r, b - ky], [r - kx, b], [r - rx, b]],
            line([r - rx, b], [x + rx, b]),
            [[x + rx, b], [x + kx, b], [x, b - ky], [x, b - ry]],
            line([x, b - ry], [x, y + ry]),
            [[x, y + ry], [x, y + ky], [x + kx, y], [x + rx, y]],
        ],
        closed: true,
    }
}

struct Gradient {
    kind: GradientKind,
    start: [f64; 2],
    end: [f64; 2],
    highlight: (f64, f64),
    stops: Vec<GradientStop>,
}

enum Brush {
    Solid(Rgba),
    Gradient(Gradient),
}

struct Builder<'a> {
    els: &'a [El],
    ids: HashMap<&'a str, usize>,
    rules: Vec<Rule>,
    warnings: Vec<String>,
    uid: &'a mut u64,
    nodes: usize,
}

#[derive(Clone, Copy)]
struct Frame {
    viewport: [f64; 2],
    ctm: Affine,
    depth: usize,
}

impl Frame {
    fn diag(&self) -> f64 {
        (self.viewport[0].hypot(self.viewport[1])) / std::f64::consts::SQRT_2
    }
}

impl<'a> Builder<'a> {
    fn warn(&mut self, message: String) {
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    fn props(&self, el: &El) -> HashMap<String, String> {
        let mut props: HashMap<String, String> =
            el.attrs.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
        let classes: Vec<&str> = el.attr("class").unwrap_or("").split_whitespace().collect();
        let mut matched: Vec<&Rule> = self
            .rules
            .iter()
            .filter(|r| {
                r.tag.as_ref().is_none_or(|t| *t == el.tag)
                    && r.id.as_deref().is_none_or(|id| el.attr("id") == Some(id))
                    && r.classes.iter().all(|c| classes.contains(&c.as_str()))
            })
            .collect();
        matched.sort_by_key(|r| r.specificity);
        props.extend(matched.iter().flat_map(|r| r.decls.iter().cloned()));
        props.extend(declarations(el.attr("style").unwrap_or("")));
        props
    }

    fn children(&mut self, el: &'a El, style: &Style, frame: Frame) -> Vec<SvgNode> {
        el.children
            .iter()
            .filter_map(|c| match c {
                Child::El(i) => self.node(*i, style, Frame { depth: frame.depth + 1, ..frame }),
                Child::Text(_) => None,
            })
            .collect()
    }

    fn node(&mut self, index: usize, parent: &Style, frame: Frame) -> Option<SvgNode> {
        let els = self.els;
        let el = els.get(index)?;
        let tag = el.tag.as_str();
        match tag {
            "defs" | "style" | "title" | "desc" | "metadata" | "symbol" | "linearGradient" | "radialGradient" | "script" => {
                return None;
            }
            "pattern" | "filter" | "mask" | "marker" | "clipPath" => {
                self.warn(format!("unsupported svg <{tag}>"));
                return None;
            }
            _ => {}
        }
        self.nodes += 1;
        if frame.depth > MAX_DEPTH || self.nodes > MAX_NODES {
            self.warn("svg nesting or element limit reached".to_string());
            return None;
        }
        let props = self.props(el);
        if props.get("display").is_some_and(|d| d == "none") {
            return None;
        }
        for name in ["filter", "mask", "clip-path", "marker-start", "marker-mid", "marker-end"] {
            if props.get(name).is_some_and(|v| v != "none") {
                self.warn(format!("unsupported svg property `{name}`"));
            }
        }
        let style = inherit(parent, &props, frame.diag());
        let [vw, vh] = frame.viewport;
        let len = |name: &str, base: f64| props.get(name).and_then(|v| length(v, base, style.size));
        let mut node = SvgNode {
            key: el.attr("data-hf-key").unwrap_or("").to_string(),
            tag: tag.to_string(),
            transform: props.get("transform").map_or(IDENTITY, |t| parse_transform(t)),
            local: IDENTITY,
            dash_scale: 1.0,
            opacity: props.get("opacity").and_then(|v| opacity_value(v)).unwrap_or(1.0),
            items: Vec::new(),
            bounds: None,
            text: None,
            children: Vec::new(),
        };
        node.local = node.transform;
        let geom = self.geometry(tag, &props, &style, &frame);
        node.bounds = geom.as_ref().and_then(Geom::bounds);
        if let Some(authored) = props.get("pathlength").and_then(|v| length(v, 1.0, 1.0)).filter(|v| *v > 0.0) {
            node.dash_scale = match &geom {
                Some(Geom::Path(subs)) => subs_length(subs),
                Some(Geom::Rect { w, h, .. }) => 2.0 * (w + h),
                Some(Geom::Ellipse { r, .. }) => subs_length(&[ellipse_sub([0.0; 2], *r)]),
                None => authored,
            } / authored;
        }
        if let Some(origin) = props.get("transform-origin") {
            let fill_box = props.get("transform-box").is_some_and(|v| v == "fill-box");
            let [x, y, w, h] = match node.bounds {
                Some(b) if fill_box => [b[0], b[1], b[2] - b[0], b[3] - b[1]],
                _ => [0.0, 0.0, vw, vh],
            };
            let mut words = origin.split_whitespace();
            let mut axis = |base: f64| {
                let word = words.next().unwrap_or("center");
                match word {
                    "left" | "top" => 0.0,
                    "right" | "bottom" => base,
                    "center" => base / 2.0,
                    _ => length(word, base, style.size).unwrap_or(0.0),
                }
            };
            let (ox, oy) = (x + axis(w), y + axis(h));
            node.transform = mul(translate(ox, oy), mul(node.transform, translate(-ox, -oy)));
        }
        let ctm = mul(frame.ctm, node.transform);
        match tag {
            "g" | "a" | "switch" => {
                node.children = self.children(el, &style, Frame { ctm, ..frame });
            }
            "svg" | "use" => {
                let (x, y) = (len("x", vw).unwrap_or(0.0), len("y", vh).unwrap_or(0.0));
                node.transform = mul(node.transform, translate(x, y));
                let ctm = mul(frame.ctm, node.transform);
                if tag == "svg" {
                    let size = [len("width", vw).unwrap_or(vw), len("height", vh).unwrap_or(vh)];
                    node.children = vec![self.viewport(el, &style, size, Frame { ctm, ..frame })];
                } else {
                    let Some(&target) = el.href().and_then(|id| self.ids.get(id)) else {
                        self.warn("svg <use> target not found".to_string());
                        return Some(node);
                    };
                    let referenced = els.get(target)?;
                    let inner = Frame { ctm, depth: frame.depth + 1, ..frame };
                    if matches!(referenced.tag.as_str(), "symbol" | "svg") {
                        let size = [
                            len("width", vw).or_else(|| referenced.attr("width").and_then(|v| length(v, vw, style.size))).unwrap_or(vw),
                            len("height", vh).or_else(|| referenced.attr("height").and_then(|v| length(v, vh, style.size))).unwrap_or(vh),
                        ];
                        let symbol_style = inherit(&style, &self.props(referenced), frame.diag());
                        node.children = vec![self.viewport(referenced, &symbol_style, size, inner)];
                    } else {
                        node.children = self.node(target, &style, inner).into_iter().collect();
                    }
                }
            }
            "text" => self.text(el, &style, frame, &mut node),
            _ => match geom {
                Some(geom) if style.visible || !node.key.is_empty() => {
                    node.items = self.shape_items(geom, node.bounds, node.dash_scale, &style, ctm);
                    if !style.visible {
                        node.opacity = 0.0;
                    }
                }
                Some(_) => {}
                None if matches!(tag, "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path") => {}
                None => self.warn(format!("unsupported svg <{tag}>")),
            },
        }
        Some(node)
    }

    /// Children of an `<svg>` / `<symbol>` fitted into a `size` viewport.
    fn viewport(&mut self, el: &'a El, style: &Style, size: [f64; 2], frame: Frame) -> SvgNode {
        let vb = view_box_of(el).unwrap_or([0.0, 0.0, size[0], size[1]]);
        let transform = view_box_transform(vb, size[0], size[1], el.attr("preserveAspectRatio").unwrap_or(""));
        let inner = Frame { viewport: [vb[2], vb[3]], ctm: mul(frame.ctm, transform), ..frame };
        SvgNode {
            key: String::new(),
            tag: "g".to_string(),
            transform,
            local: transform,
            dash_scale: 1.0,
            opacity: 1.0,
            items: Vec::new(),
            bounds: None,
            text: None,
            children: self.children(el, style, inner),
        }
    }

    fn geometry(&mut self, tag: &str, props: &HashMap<String, String>, style: &Style, frame: &Frame) -> Option<Geom> {
        let [vw, vh] = frame.viewport;
        let get = |name: &str, base: f64| props.get(name).and_then(|v| length(v, base, style.size));
        let len = |name: &str, base: f64| get(name, base).unwrap_or(0.0);
        let dashed = !style.dashes.is_empty();
        // Keyed shapes may grow from nothing, so they keep empty geometry and their authored radius.
        let keyed = props.get("data-hf-key").is_some_and(|k| !k.is_empty());
        Some(match tag {
            "rect" => {
                let (x, y, w, h) = (len("x", vw), len("y", vh), len("width", vw), len("height", vh));
                if !keyed && (w <= 0.0 || h <= 0.0) {
                    return None;
                }
                let (w, h) = (w.max(0.0), h.max(0.0));
                let (rx, ry) = (get("rx", vw), get("ry", vh));
                if keyed && !dashed {
                    return Some(Geom::Rect { x, y, w, h, r: rx.or(ry).unwrap_or(0.0).max(0.0) });
                }
                let clamp = |r: Option<f64>, max: f64| r.unwrap_or(0.0).clamp(0.0, max);
                let (rx, ry) = (clamp(rx.or(ry), w / 2.0), clamp(ry.or(rx), h / 2.0));
                if (rx - ry).abs() < 1e-6 && !(dashed && rx > 0.0) {
                    Geom::Rect { x, y, w, h, r: rx }
                } else {
                    Geom::Path(vec![rounded_rect_sub(x, y, w, h, rx, ry)])
                }
            }
            "circle" | "ellipse" => {
                let c = [len("cx", vw), len("cy", vh)];
                let r = if tag == "circle" { [len("r", frame.diag()); 2] } else { [len("rx", vw), len("ry", vh)] };
                if !keyed && (r[0] <= 0.0 || r[1] <= 0.0) {
                    return None;
                }
                let r = r.map(|v| v.max(0.0));
                if dashed { Geom::Path(vec![ellipse_sub(c, r)]) } else { Geom::Ellipse { c, r } }
            }
            "line" => {
                let a = [len("x1", vw), len("y1", vh)];
                let b = [len("x2", vw), len("y2", vh)];
                Geom::Path(vec![Sub { start: a, segs: vec![line(a, b)], closed: false }])
            }
            "polyline" | "polygon" => {
                let v = numbers(props.get("points")?);
                let (points, _) = v.as_chunks::<2>();
                let (&first, rest) = points.split_first()?;
                let mut segs = Vec::with_capacity(rest.len() + 1);
                let mut prev = first;
                for &p in rest.iter().take(MAX_VERTICES) {
                    segs.push(line(prev, p));
                    prev = p;
                }
                let closed = tag == "polygon";
                if closed && prev != first {
                    segs.push(line(prev, first));
                }
                Geom::Path(vec![Sub { start: first, segs, closed }])
            }
            "path" => {
                let d = props.get("d")?;
                let d = d.strip_prefix("path(").map_or(d.as_str(), |p| p.trim_end_matches(')').trim_matches(['"', '\'']));
                let (subs, error) = parse_path(d);
                if let Some(e) = error {
                    self.warn(e);
                }
                Geom::Path(subs)
            }
            _ => return None,
        })
    }

    fn stops(&mut self, el: &El) -> Vec<GradientStop> {
        let mut stops = Vec::new();
        let mut last = 0.0_f64;
        for child in &el.children {
            let Child::El(i) = child else { continue };
            let Some(stop) = self.els.get(*i).filter(|e| e.tag == "stop") else { continue };
            let props = self.props(stop);
            last = props.get("offset").and_then(|v| length(v, 1.0, 1.0)).unwrap_or(0.0).clamp(last, 1.0);
            let mut color = props.get("stop-color").and_then(|v| color_value(v)).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            color[3] *= props.get("stop-opacity").and_then(|v| opacity_value(v)).unwrap_or(1.0);
            stops.push(GradientStop { offset: last, color });
        }
        stops
    }

    /// Resolves gradient `id` for geometry with `bounds`. The engine evaluates gradients in pixel
    /// space, so end points are solved there through `ctm` and mapped back to user space.
    fn brush(&mut self, id: &str, bounds: Option<[f64; 4]>, ctm: Affine, frame_size: [f64; 2]) -> Option<Brush> {
        let els = self.els;
        let mut chain: Vec<&El> = Vec::new();
        let mut at = self.ids.get(id).copied();
        while let Some(el) = at.and_then(|i| els.get(i))
            && chain.len() < 16
        {
            chain.push(el);
            at = el.href().and_then(|h| self.ids.get(h).copied());
        }
        let first = *chain.first()?;
        let kind = match first.tag.as_str() {
            "linearGradient" => GradientKind::Linear,
            "radialGradient" => GradientKind::Radial,
            other => {
                self.warn(format!("unsupported svg paint server <{other}>"));
                return None;
            }
        };
        let attr = |name: &str| chain.iter().find_map(|e| e.attr(name));
        let mut stops = Vec::new();
        for el in &chain {
            stops = self.stops(el);
            if !stops.is_empty() {
                break;
            }
        }
        let last = stops.last()?.color;
        if stops.len() == 1 {
            return Some(Brush::Solid(last));
        }
        if attr("spreadMethod").is_some_and(|s| s != "pad") {
            self.warn("svg gradient spreadMethod other than pad is unsupported".to_string());
        }
        let user_space = attr("gradientUnits") == Some("userSpaceOnUse");
        let [vw, vh] = if user_space { frame_size } else { [1.0, 1.0] };
        let diag = vw.hypot(vh) / std::f64::consts::SQRT_2;
        let coord = |name: &str, default: f64, base: f64| {
            attr(name).and_then(|v| length(v, base, 16.0)).unwrap_or(default * base)
        };
        let mut matrix = attr("gradientTransform").map_or(IDENTITY, parse_transform);
        if !user_space {
            let b = bounds?;
            let (w, h) = (b[2] - b[0], b[3] - b[1]);
            if w <= 0.0 || h <= 0.0 {
                return Some(Brush::Solid(last));
            }
            matrix = mul([w, 0.0, 0.0, h, b[0], b[1]], matrix);
        }
        let pixel = mul(ctm, matrix);
        let inverse = invert(ctm)?;
        let inv_pixel = invert(pixel)?;
        let mut highlight = (0.0, 0.0);
        let (start, end) = match kind {
            GradientKind::Linear => {
                let p1 = [coord("x1", 0.0, vw), coord("y1", 0.0, vh)];
                let d = [coord("x2", 1.0, vw) - p1[0], coord("y2", 0.0, vh) - p1[1]];
                let d2 = d[0] * d[0] + d[1] * d[1];
                if d2 <= 0.0 {
                    return Some(Brush::Solid(last));
                }
                let n = [
                    (inv_pixel[0] * d[0] + inv_pixel[1] * d[1]) / d2,
                    (inv_pixel[2] * d[0] + inv_pixel[3] * d[1]) / d2,
                ];
                let n2 = n[0] * n[0] + n[1] * n[1];
                let s = apply(pixel, p1);
                (apply(inverse, s), apply(inverse, [s[0] + n[0] / n2, s[1] + n[1] / n2]))
            }
            GradientKind::Radial => {
                let c = [coord("cx", 0.5, vw), coord("cy", 0.5, vh)];
                let r = coord("r", 0.5, diag);
                let [a, b, m, d, ..] = pixel;
                let radius = r * (a * d - b * m).abs().sqrt();
                if radius <= 0.0 {
                    return Some(Brush::Solid(last));
                }
                if (a.hypot(b) - m.hypot(d)).abs() > 0.02 * a.hypot(b) || (a * m + b * d).abs() > 0.02 * (a * a + b * b) {
                    self.warn("elliptical svg radial gradient approximated by a circle".to_string());
                }
                let s = apply(pixel, c);
                let fx = attr("fx").and_then(|v| length(v, vw, 16.0)).unwrap_or(c[0]);
                let fy = attr("fy").and_then(|v| length(v, vh, 16.0)).unwrap_or(c[1]);
                let f = apply(pixel, [fx, fy]);
                let (dx, dy) = (f[0] - s[0], f[1] - s[1]);
                if dx.hypot(dy) > 1e-9 {
                    highlight = ((dx.hypot(dy) / radius * 100.0).min(99.0), dy.atan2(dx).to_degrees());
                }
                (apply(inverse, s), apply(inverse, [s[0] + radius, s[1]]))
            }
        };
        Some(Brush::Gradient(Gradient { kind, start, end, highlight, stops }))
    }

    fn resolve(&mut self, p: &Paint, style: &Style, bounds: Option<[f64; 4]>, ctm: Affine) -> Option<Brush> {
        match p {
            Paint::None => None,
            Paint::Color(c) => Some(Brush::Solid(*c)),
            Paint::Current => Some(Brush::Solid(style.color)),
            Paint::Url(id, fallback) => {
                // Percentages in userSpaceOnUse gradients use the root viewBox.
                let size = self.els.iter().find(|e| e.tag == "svg").and_then(view_box_of).map_or([300.0, 150.0], |v| [v[2], v[3]]);
                self.brush(id, bounds, ctm, size).or_else(|| fallback.map(Brush::Solid))
            }
        }
    }

    fn shape_items(
        &mut self,
        geom: Geom,
        bounds: Option<[f64; 4]>,
        dash_scale: f64,
        style: &Style,
        ctm: Affine,
    ) -> Vec<ShapeItem> {
        let scale = ctm[0].hypot(ctm[1]).max(ctm[2].hypot(ctm[3]));
        let mut items = Vec::new();
        match geom {
            Geom::Rect { x, y, w, h, r } => items.push(ShapeItem::Rect {
                uid: next(self.uid),
                name: "Rect".to_string(),
                enabled: true,
                size: vec2(self.uid, "Size", [w, h]),
                position: vec2(self.uid, "Position", [x + w / 2.0, y + h / 2.0]),
                roundness: scalar(self.uid, "Roundness", r),
                reversed: false,
            }),
            Geom::Ellipse { c, r } => items.push(ShapeItem::Ellipse {
                uid: next(self.uid),
                name: "Ellipse".to_string(),
                enabled: true,
                size: vec2(self.uid, "Size", [2.0 * r[0], 2.0 * r[1]]),
                position: vec2(self.uid, "Position", c),
                reversed: false,
            }),
            Geom::Path(subs) => {
                for sub in subs.iter().filter(|s| !s.segs.is_empty()) {
                    items.push(ShapeItem::Path {
                        uid: next(self.uid),
                        name: "Path".to_string(),
                        enabled: true,
                        path: prop(self.uid, "Path", PropValue::Path(to_bezier(sub, scale))),
                        reversed: false,
                    });
                }
            }
        }
        if items.is_empty() {
            return items;
        }
        if let Some(brush) = self.resolve(&style.stroke, style, bounds, ctm) {
            // The engine drops dash entries under 0.05 px, which would shift the pattern.
            let min_dash = 0.06 / scale.max(1e-3);
            let dashes: Vec<Property> =
                style.dashes.iter().map(|d| scalar(self.uid, "Dash", (d * dash_scale).max(min_dash))).collect();
            let dash_offset = scalar(self.uid, "Dash Offset", style.dash_offset * dash_scale);
            let width = scalar(self.uid, "Stroke Width", style.width);
            let miter_limit = scalar(self.uid, "Miter Limit", style.miter);
            items.push(match brush {
                Brush::Solid(c) => ShapeItem::Stroke {
                    uid: next(self.uid),
                    name: "Stroke".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: prop(self.uid, "Color", PropValue::Color(c)),
                    opacity: scalar(self.uid, "Opacity", style.stroke_opacity * 100.0),
                    width,
                    line_cap: style.cap,
                    line_join: style.join,
                    miter_limit,
                    dashes,
                    dash_offset,
                },
                Brush::Gradient(g) => ShapeItem::GradientStroke {
                    uid: next(self.uid),
                    name: "Gradient Stroke".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    kind: g.kind,
                    start_point: vec2(self.uid, "Start Point", g.start),
                    end_point: vec2(self.uid, "End Point", g.end),
                    highlight_length: scalar(self.uid, "Highlight Length", g.highlight.0),
                    highlight_angle: scalar(self.uid, "Highlight Angle", g.highlight.1),
                    stops: g.stops,
                    opacity: scalar(self.uid, "Opacity", style.stroke_opacity * 100.0),
                    width,
                    line_cap: style.cap,
                    line_join: style.join,
                    miter_limit,
                    dashes,
                    dash_offset,
                },
            });
        }
        if let Some(brush) = self.resolve(&style.fill, style, bounds, ctm) {
            let opacity = scalar(self.uid, "Opacity", style.fill_opacity * 100.0);
            items.push(match brush {
                Brush::Solid(c) => ShapeItem::Fill {
                    uid: next(self.uid),
                    name: "Fill".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    color: prop(self.uid, "Color", PropValue::Color(c)),
                    opacity,
                    fill_rule: style.rule,
                },
                Brush::Gradient(g) => ShapeItem::GradientFill {
                    uid: next(self.uid),
                    name: "Gradient Fill".to_string(),
                    enabled: true,
                    blend_mode: BlendMode::Normal,
                    kind: g.kind,
                    start_point: vec2(self.uid, "Start Point", g.start),
                    end_point: vec2(self.uid, "End Point", g.end),
                    highlight_length: scalar(self.uid, "Highlight Length", g.highlight.0),
                    highlight_angle: scalar(self.uid, "Highlight Angle", g.highlight.1),
                    stops: g.stops,
                    opacity,
                    fill_rule: style.rule,
                },
            });
        }
        items
    }

    fn text(&mut self, el: &'a El, style: &Style, frame: Frame, node: &mut SvgNode) {
        let mut chunks = Vec::new();
        let mut cursor = [0.0, 0.0];
        self.text_chunks(el, style, frame, &mut cursor, &mut chunks, 0);
        if let Some((_, first)) = chunks.first_mut() {
            first.text = first.text.trim_start().to_string();
        }
        if let Some((_, last)) = chunks.last_mut() {
            last.text = last.text.trim_end().to_string();
        }
        chunks.retain(|(key, t)| !t.text.is_empty() || !key.is_empty());
        if chunks.len() == 1 && chunks.first().is_some_and(|(key, _)| key.is_empty() || *key == node.key) {
            node.text = chunks.pop().map(|c| c.1);
            return;
        }
        node.children = chunks
            .into_iter()
            .map(|(key, text)| SvgNode {
                key: if key == node.key { String::new() } else { key },
                tag: "tspan".to_string(),
                transform: IDENTITY,
                local: IDENTITY,
                dash_scale: 1.0,
                opacity: 1.0,
                items: Vec::new(),
                bounds: None,
                text: Some(text),
                children: Vec::new(),
            })
            .collect();
    }

    fn text_chunks(
        &mut self,
        el: &'a El,
        style: &Style,
        frame: Frame,
        cursor: &mut [f64; 2],
        out: &mut Vec<(String, SvgText)>,
        depth: usize,
    ) {
        let [vw, vh] = frame.viewport;
        let first = |name: &str, base: f64| {
            el.attr(name).and_then(|v| v.split([',', ' ']).find_map(|p| length(p, base, style.size)))
        };
        cursor[0] = first("x", vw).unwrap_or(cursor[0]) + first("dx", vw).unwrap_or(0.0);
        cursor[1] = first("y", vh).unwrap_or(cursor[1]) + first("dy", vh).unwrap_or(0.0);
        let mut flows = depth > 0 && ["x", "y", "dx", "dy"].iter().all(|a| el.attr(a).is_none());
        let empty = [Child::Text(String::new())];
        let keyed = el.attr("data-hf-key").is_some_and(|k| !k.is_empty());
        let children: &[Child] = if el.children.is_empty() && keyed { &empty } else { &el.children };
        for child in children {
            match child {
                Child::Text(raw) => {
                    let mut text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                    if text.is_empty() && !raw.is_empty() {
                        continue;
                    }
                    if raw.starts_with(char::is_whitespace) {
                        text.insert(0, ' ');
                    }
                    if raw.ends_with(char::is_whitespace) {
                        text.push(' ');
                    }
                    let fill = match self.resolve(&style.fill, style, None, frame.ctm) {
                        Some(Brush::Solid(mut c)) => {
                            c[3] *= style.fill_opacity;
                            c
                        }
                        Some(Brush::Gradient(g)) => g.stops.first().map_or([0.0; 4], |s| s.color),
                        None => [0.0; 4],
                    };
                    if matches!(style.fill, Paint::Url(..)) || !matches!(style.stroke, Paint::None) {
                        self.warn("svg text gradient fill and stroke are unsupported".to_string());
                    }
                    let chunk = SvgText {
                        x: cursor[0],
                        y: cursor[1],
                        font_family: style.family.clone(),
                        font_size: style.size,
                        font_weight: style.weight,
                        italic: style.italic,
                        letter_spacing: style.spacing,
                        anchor: style.anchor.clone(),
                        fill: if style.visible { fill } else { [0.0; 4] },
                        baseline: style.baseline.clone(),
                        flows: flows && !out.is_empty(),
                        text,
                    };
                    flows = true;
                    // Estimated advance for runs that do not position themselves.
                    cursor[0] += chunk.text.chars().count() as f64 * (0.55 * style.size + style.spacing);
                    out.push((el.attr("data-hf-key").unwrap_or("").to_string(), chunk));
                }
                Child::El(i) => {
                    let Some(span) = self.els.get(*i).filter(|_| depth < MAX_DEPTH) else { continue };
                    let props = self.props(span);
                    if props.get("display").is_some_and(|d| d == "none") {
                        continue;
                    }
                    let style = inherit(style, &props, frame.diag());
                    self.text_chunks(span, &style, frame, cursor, out, depth + 1);
                    flows = true;
                }
            }
        }
    }
}

/// Parses SVG markup for display in a `width x height` box. Supports rect, circle, ellipse, line,
/// polyline, polygon, path (all commands), text/tspan, g, svg, use/symbol/defs, linear/radial
/// gradients, inheritance, inline `style`, dashes, caps, joins, fill-rule. `uid` allocates engine ids.
pub fn parse_svg(markup: &str, width: f64, height: f64, current_color: Rgba, uid: &mut u64) -> Result<SvgScene, String> {
    let els = read_xml(markup);
    let index = els.iter().position(|e| e.tag == "svg").ok_or("no <svg> element")?;
    let svg = els.get(index).ok_or("no <svg> element")?;
    let mut ids = HashMap::new();
    for (i, el) in els.iter().enumerate() {
        if let Some(id) = el.attr("id") {
            ids.entry(id).or_insert(i);
        }
    }
    let mut builder = Builder { els: &els, ids, rules: Vec::new(), warnings: Vec::new(), uid, nodes: 0 };
    for el in els.iter().filter(|e| e.tag == "style") {
        for child in &el.children {
            if let Child::Text(css) = child {
                parse_rules(css, &mut builder.rules, &mut builder.warnings);
            }
        }
    }
    let view_box = view_box_of(svg).unwrap_or([0.0, 0.0, width, height]);
    let root_transform = view_box_transform(view_box, width, height, svg.attr("preserveAspectRatio").unwrap_or(""));
    let frame = Frame { viewport: [view_box[2], view_box[3]], ctm: root_transform, depth: 0 };
    let initial = Style {
        fill: Paint::Color([0.0, 0.0, 0.0, 1.0]),
        stroke: Paint::None,
        color: current_color,
        fill_opacity: 1.0,
        stroke_opacity: 1.0,
        width: 1.0,
        cap: LineCap::Butt,
        join: LineJoin::Miter,
        miter: 4.0,
        dashes: Vec::new(),
        dash_offset: 0.0,
        rule: FillRule::NonZero,
        family: "sans-serif".to_string(),
        size: 16.0,
        weight: 400,
        italic: false,
        spacing: 0.0,
        anchor: "start".to_string(),
        baseline: String::new(),
        visible: true,
    };
    let props = builder.props(svg);
    let style = inherit(&initial, &props, frame.diag());
    let root = SvgNode {
        key: svg.attr("data-hf-key").unwrap_or("").to_string(),
        tag: "svg".to_string(),
        transform: IDENTITY,
        local: IDENTITY,
        dash_scale: 1.0,
        // The outer element's CSS box (opacity, transform) belongs to the HTML layout.
        opacity: 1.0,
        items: Vec::new(),
        bounds: None,
        text: None,
        children: builder.children(svg, &style, frame),
    };
    Ok(SvgScene { view_box, root_transform, root, warnings: builder.warnings })
}

/// Engine path of an ellipse outline as SVG strokes it.
pub(crate) fn ellipse_path(c: [f64; 2], r: [f64; 2]) -> BezierPath {
    to_bezier(&ellipse_sub(c, r), 1.0)
}

pub(crate) fn group(uid: &mut u64, name: &str, m: &Affine, opacity: f64, items: Vec<ShapeItem>) -> ShapeItem {
    let (tx, ty, rot, sx, sy, skew) = affine_decompose(m);
    let transform = ShapeTransform {
        anchor_point: vec2(uid, "Anchor Point", [0.0, 0.0]),
        position: vec2(uid, "Position", [tx, ty]),
        scale: vec2(uid, "Scale", [sx * 100.0, sy * 100.0]),
        skew: scalar(uid, "Skew", skew),
        skew_axis: scalar(uid, "Skew Axis", 0.0),
        rotation: scalar(uid, "Rotation", rot),
        opacity: scalar(uid, "Opacity", opacity * 100.0),
    };
    ShapeItem::Group {
        uid: next(uid),
        name: name.to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items,
        transform,
    }
}

fn flatten_node(node: &SvgNode, uid: &mut u64) -> Option<ShapeItem> {
    // The engine draws a list's own paints above its groups and earlier groups above later ones.
    let mut items = node.items.clone();
    items.extend(node.children.iter().rev().filter_map(|c| flatten_node(c, uid)));
    (!items.is_empty()).then(|| group(uid, &node.tag, &node.transform, node.opacity, items))
}

/// Collapses a whole scene (sans text) into one item list positioned in box space.
pub fn flatten_scene(scene: &SvgScene, uid: &mut u64) -> Vec<ShapeItem> {
    flatten_node(&scene.root, uid)
        .map(|root| group(uid, "viewBox", &scene.root_transform, 1.0, vec![root]))
        .into_iter()
        .collect()
}

/// The property driven by SVG attribute / CSS property `attr` of a `tag` node's items.
/// Geometry maps to engine vectors: `r`/`width`/`height` (and ellipse `rx`/`ry`) -> `Size`,
/// `cx`/`cy`/`x`/`y` -> centre `Position`; rect `rx` -> scalar `Roundness`.
/// `fill-opacity`/`stroke-opacity` are percentages. Element `opacity` lives in `SvgNode::opacity`.
pub fn attr_property_mut<'a>(node_items: &'a mut [ShapeItem], tag: &str, attr: &str) -> Option<&'a mut Property> {
    node_items.iter_mut().find_map(|item| match item {
        ShapeItem::Rect { size, position, roundness, .. } => match attr {
            "width" | "height" => Some(size),
            "x" | "y" => Some(position),
            "rx" | "ry" if tag == "rect" => Some(roundness),
            _ => None,
        },
        ShapeItem::Ellipse { size, position, .. } => match attr {
            "r" | "rx" | "ry" => Some(size),
            "cx" | "cy" => Some(position),
            _ => None,
        },
        ShapeItem::Path { path, .. } => (attr == "d").then_some(path),
        ShapeItem::Stroke { color, opacity, width, dash_offset, .. } => match attr {
            "stroke" => Some(color),
            "stroke-opacity" => Some(opacity),
            "stroke-width" => Some(width),
            "stroke-dashoffset" => Some(dash_offset),
            _ => None,
        },
        ShapeItem::GradientStroke { opacity, width, dash_offset, .. } => match attr {
            "stroke-opacity" => Some(opacity),
            "stroke-width" => Some(width),
            "stroke-dashoffset" => Some(dash_offset),
            _ => None,
        },
        ShapeItem::Fill { color, opacity, .. } => match attr {
            "fill" => Some(color),
            "fill-opacity" => Some(opacity),
            _ => None,
        },
        ShapeItem::GradientFill { opacity, .. } => (attr == "fill-opacity").then_some(opacity),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::compositor::shapes::render_shape_layer;

    fn scene(body: &str) -> SvgScene {
        let svg = format!(r#"<svg viewBox="0 0 100 100">{body}</svg>"#);
        parse_svg(&svg, 100.0, 100.0, [0.0, 1.0, 0.0, 1.0], &mut 0).unwrap_or_else(|e| unreachable!("{e}"))
    }

    fn px(s: &SvgScene, size: u32, x: i32, y: i32) -> [u8; 4] {
        let img = render_shape_layer(&flatten_scene(s, &mut 1000), size, size, 0.0, [0.0, 0.0]);
        img.get_pixel(x, y).map(|v| (v * 255.0).round() as u8)
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    #[test]
    fn document_order_and_stroke_over_fill() {
        let s = scene(
            r##"<rect x="10" y="10" width="80" height="80" fill="#f00"/>
               <rect x="30" y="30" width="40" height="40" fill="#f00" stroke="#00f" stroke-width="10"/>
               <rect x="45" y="45" width="10" height="10"/>"##,
        );
        assert_eq!(px(&s, 100, 15, 15), RED);
        assert_eq!(px(&s, 100, 32, 50), BLUE);
        assert_eq!(px(&s, 100, 50, 50), BLACK);
        assert_eq!(px(&s, 100, 5, 5), CLEAR);
    }

    #[test]
    fn view_box_scales_and_preserve_aspect_ratio_centres() {
        let s = parse_svg(r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#f00"/></svg>"##, 200.0, 100.0, [0.0; 4], &mut 0)
            .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(s.root_transform, [10.0, 0.0, 0.0, 10.0, 50.0, 0.0]);
        assert_eq!(px(&s, 200, 55, 95), RED);
        assert_eq!(px(&s, 200, 45, 50), CLEAR);
        assert_eq!(view_box_transform([0.0, 0.0, 10.0, 10.0], 200.0, 100.0, "xMaxYMax slice"), [20.0, 0.0, 0.0, 20.0, 0.0, -100.0]);
    }

    #[test]
    fn arc_flags_select_the_side_and_parse_packed() {
        // Sweep from left to right: positive direction goes over the top.
        let s = scene(r##"<path d="M10 50A40 40 0 0190 50Z" fill="#f00"/>"##);
        assert_eq!(px(&s, 100, 50, 20), RED);
        assert_eq!(px(&s, 100, 50, 80), CLEAR);
        assert!((path_length("M10 50A40 40 0 0 1 90 50") - 125.66).abs() < 0.1);
        assert_eq!(path_to_beziers("M0 0h10v10z").map(|p| (p.len(), p[0].vertices.len(), p[0].closed)), Ok((1, 3, true)));
        assert!(path_to_beziers("L1 1").is_err());
    }

    #[test]
    fn gradient_left_to_right_with_href_and_non_square_bbox() {
        let s = scene(
            r##"<defs><linearGradient id="b"><stop offset="0" stop-color="#f00"/><stop offset="1" style="stop-color:#00f"/></linearGradient>
               <linearGradient id="a" href="#b" x2="1" y2="1"/></defs>
               <rect width="100" height="20" fill="url(#b)"/><rect y="50" width="100" height="10" fill="url(#a)"/>"##,
        );
        assert!(px(&s, 100, 2, 10)[0] > 240);
        assert!(px(&s, 100, 97, 10)[2] > 240);
        // Bounding-box diagonal: isolines run corner to corner, so the box centre is the midpoint
        // and the top-right corner matches it.
        let (mid, corner) = (px(&s, 100, 49, 54), px(&s, 100, 99, 50));
        assert!(mid[0].abs_diff(mid[2]) < 20 && corner[0].abs_diff(corner[2]) < 20, "{mid:?} {corner:?}");
    }

    #[test]
    fn group_transform_matches_svg_and_css() {
        let s = scene(r##"<g transform="translate(50 50) rotate(90)"><rect width="30" height="10" fill="#f00"/></g>"##);
        assert_eq!(px(&s, 100, 45, 70), RED);
        assert_eq!(px(&s, 100, 70, 55), CLEAR);
        let s = scene(r##"<rect width="10" height="10" fill="#f00" style="transform: translate(60px, 0) scale(2)"/>"##);
        assert_eq!(px(&s, 100, 75, 15), RED);
    }

    #[test]
    fn decomposition_round_trips_through_engine_matrix() {
        let m = parse_transform("translate(3,4) rotate(30) skewX(20) scale(2,-3)");
        let item = group(&mut 0, "g", &m, 1.0, Vec::new());
        let ShapeItem::Group { transform, .. } = item else { unreachable!() };
        let (e, _) = rattlefx_engine::compositor::shapes::Mat2D::from_shape_transform(&transform, 0.0);
        for (got, want) in [e.a, e.b, e.c, e.d, e.tx, e.ty].iter().zip(m) {
            assert!((f64::from(*got) - want).abs() < 1e-4, "{got} {want}");
        }
    }

    #[test]
    fn cascade_current_color_and_even_odd() {
        let s = scene(
            r##"<style>.a{fill:currentColor} path{fill-rule:evenodd}</style>
               <path class="a" fill="#f00" d="M0 0H100V100H0Z M25 25H75V75H25Z"/>"##,
        );
        assert_eq!(px(&s, 100, 10, 10), [0, 255, 0, 255]);
        assert_eq!(px(&s, 100, 50, 50), CLEAR);
        let s = scene(r##"<rect width="9" height="9" fill="#f00" style="fill:#00f"/>"##);
        assert_eq!(px(&s, 100, 4, 4), BLUE);
    }

    #[test]
    fn use_symbol_is_positioned_scaled_and_recursion_terminates() {
        let s = scene(
            r##"<symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#f00"/></symbol>
               <use href="#s" x="40" y="40" width="20" height="20"/><g id="loop"><use href="#loop"/></g>"##,
        );
        assert_eq!(px(&s, 100, 58, 58), RED);
        assert_eq!(px(&s, 100, 62, 62), CLEAR);
        assert!(s.warnings.iter().any(|w| w.contains("limit")));
    }

    #[test]
    fn dashed_circle_starts_at_three_oclock_and_honours_path_length() {
        let s = scene(
            r##"<circle cx="50" cy="50" r="40" fill="none" stroke="#f00" stroke-width="10" pathLength="100" stroke-dasharray="25 75"/>"##,
        );
        assert_eq!(px(&s, 100, 78, 78), RED);
        assert_eq!(px(&s, 100, 78, 21), CLEAR);
        assert_eq!(px(&s, 100, 21, 78), CLEAR);
    }

    #[test]
    fn native_shapes_expose_animatable_properties() {
        let mut s = scene(r##"<circle cx="5" cy="6" r="4" stroke="#f00"/>"##);
        let items = &mut s.root.children[0].items;
        assert_eq!(attr_property_mut(items, "circle", "r").map(|p| p.value.clone()), Some(PropValue::Vec2([8.0, 8.0])));
        assert_eq!(attr_property_mut(items, "circle", "stroke-width").map(|p| p.value.clone()), Some(PropValue::Scalar(1.0)));
        assert!(attr_property_mut(items, "circle", "opacity").is_none());
    }

    #[test]
    fn text_runs_split_per_tspan() {
        let s = scene(r##"<text x="10" y="20" text-anchor="middle" font-size="10">A<tspan x="10" dy="12" fill="#f00">B &amp; C</tspan></text>"##);
        let text = &s.root.children[0];
        let got: Vec<_> = text.children.iter().filter_map(|c| c.text.as_ref()).map(|t| (t.text.as_str(), t.x, t.y)).collect();
        assert_eq!(got, [("A", 10.0, 20.0), ("B & C", 10.0, 32.0)]);
        assert_eq!(text.children[1].text.as_ref().map(|t| t.anchor.as_str()), Some("middle"));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for bad in ["<svg><path d=\"M1e999 é\"/><g é=€><<<&#xZZ;", "<svg viewBox='0 0 0 0'><use href='#x'/><text><tspan>", "<svg><!--"] {
            assert!(parse_svg(bad, 10.0, 10.0, [0.0; 4], &mut 0).is_ok());
        }
        let deep = format!("<svg>{}", "<g>".repeat(100_000));
        assert!(parse_svg(&deep, 10.0, 10.0, [0.0; 4], &mut 0).is_ok());
    }
}
