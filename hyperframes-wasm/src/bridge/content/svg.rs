//! Inline SVG -> shape groups in layer space, with every transform baked into the paths.

use hyperframes_bridge::api::HfRect;
use rattlefx_engine::model::{BezierPath, BezierVertex, FillRule, LineCap, LineJoin, PropValue, ShapeItem};

use super::super::css::{self, Paint, Rgba};
use super::super::dom::{Dom, NodeKind, parse_decls};
use super::super::parse::{Css, number, split_top};
use super::{Pen, fill, group, prop, stroke};

type Affine = [f64; 6];

fn mul(a: Affine, b: Affine) -> Affine {
    [
        a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn numbers(s: &str) -> Vec<f64> {
    let mut lex = Lexer(s);
    std::iter::from_fn(|| lex.number()).collect()
}

fn transform(s: &str) -> Affine {
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for f in s.split(')') {
        let Some((name, args)) = f.split_once('(') else { continue };
        let v = numbers(args);
        let at = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
        let t = match name.trim_matches(|c: char| c == ',' || c.is_whitespace()) {
            "translate" => [1.0, 0.0, 0.0, 1.0, at(0, 0.0), at(1, 0.0)],
            "scale" => [at(0, 1.0), 0.0, 0.0, at(1, at(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let (s, c) = at(0, 0.0).to_radians().sin_cos();
                let (x, y) = (at(1, 0.0), at(2, 0.0));
                [c, s, -s, c, x - c * x + s * y, y - s * x - c * y]
            }
            "skewX" => [1.0, 0.0, at(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, at(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            "matrix" if v.len() == 6 => [v[0], v[1], v[2], v[3], v[4], v[5]],
            _ => continue,
        };
        m = mul(m, t);
    }
    m
}

struct Lexer<'a>(&'a str);

impl Lexer<'_> {
    fn skip(&mut self) {
        self.0 = self.0.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let b = self.0.as_bytes();
        let digits = |mut i: usize| {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            i
        };
        let mut end = digits(usize::from(matches!(b.first(), Some(b'+' | b'-'))));
        if b.get(end) == Some(&b'.') {
            end = digits(end + 1);
        }
        if matches!(b.get(end), Some(b'e' | b'E')) {
            let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
            if digits(from) > from {
                end = digits(from);
            }
        }
        let v = self.0.get(..end)?.parse::<f64>().ok().filter(|v| v.is_finite())?;
        self.0 = &self.0[end..];
        Some(v)
    }

    /// Arc flags may be packed without separators (`a1 1 0 01.5 2`).
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let on = match self.0.as_bytes().first()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.0 = &self.0[1..];
        Some(on)
    }

    fn command(&mut self) -> Option<char> {
        self.skip();
        let c = self.0.chars().next().filter(char::is_ascii_alphabetic)?;
        self.0 = &self.0[1..];
        Some(c)
    }
}

fn curve(path: &mut BezierPath, c1: [f64; 2], c2: [f64; 2], end: [f64; 2]) {
    if let Some(p) = path.vertices.last_mut() {
        p.out_tangent = [c1[0] - p.pos[0], c1[1] - p.pos[1]];
    }
    path.vertices.push(BezierVertex::new(end, [c2[0] - end[0], c2[1] - end[1]], [0.0; 2]));
}

/// SVG 1.1 F.6.5 endpoint arc, one cubic per quarter turn.
fn arc(path: &mut BezierPath, from: [f64; 2], r: [f64; 2], deg: f64, large: bool, sweep: bool, to: [f64; 2]) {
    let (mut rx, mut ry) = (r[0].abs(), r[1].abs());
    if rx < 1e-9 || ry < 1e-9 || from == to {
        path.vertices.push(BezierVertex::corner(to[0], to[1]));
        return;
    }
    let (sin, cos) = deg.to_radians().sin_cos();
    let (hx, hy) = ((from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0);
    let (x, y) = (cos * hx + sin * hy, cos * hy - sin * hx);
    let grow = (x / rx).hypot(y / ry).max(1.0);
    (rx, ry) = (rx * grow, ry * grow);
    let d = (rx * y).powi(2) + (ry * x).powi(2);
    let k = (((rx * ry).powi(2) - d).max(0.0) / d).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (ux, uy) = (k * rx * y / ry, -k * ry * x / rx);
    let centre = [cos * ux - sin * uy + (from[0] + to[0]) / 2.0, sin * ux + cos * uy + (from[1] + to[1]) / 2.0];
    let a0 = ((y - uy) / ry).atan2((x - ux) / rx);
    let mut span = ((-y - uy) / ry).atan2((-x - ux) / rx) - a0;
    let turn = std::f64::consts::TAU;
    if sweep && span < 0.0 {
        span += turn;
    } else if !sweep && span > 0.0 {
        span -= turn;
    }
    let n = (span.abs() / (turn / 4.0) - 1e-9).ceil().max(1.0);
    let step = span / n;
    let t = 4.0 / 3.0 * (step / 4.0).tan();
    let map = |x: f64, y: f64| [centre[0] + cos * rx * x - sin * ry * y, centre[1] + sin * rx * x + cos * ry * y];
    for i in 0..n as usize {
        let (s0, c0) = (a0 + step * i as f64).sin_cos();
        let (s1, c1) = (a0 + step * (i + 1) as f64).sin_cos();
        curve(path, map(c0 - t * s0, s0 + t * c0), map(c1 + t * s1, s1 - t * c1), map(c1, s1));
    }
}

fn path_data(d: &str) -> Vec<BezierPath> {
    let mut out = Vec::new();
    // Drawing stops at the first malformed segment, as browsers do.
    let _ = read_path(d, &mut out);
    out.retain(|p: &BezierPath| p.vertices.len() > 1);
    out
}

fn read_path(d: &str, out: &mut Vec<BezierPath>) -> Option<()> {
    let mut lex = Lexer(d);
    let (mut cur, mut start) = ([0.0f64; 2], [0.0f64; 2]);
    let mut ctrl = None;
    let mut cmd = lex.command()?;
    loop {
        let base = if cmd.is_ascii_lowercase() { cur } else { [0.0; 2] };
        let up = cmd.to_ascii_uppercase();
        let point = |lex: &mut Lexer| Some([lex.number()? + base[0], lex.number()? + base[1]]);
        if up == 'M' {
            cur = point(&mut lex)?;
            start = cur;
            out.push(BezierPath { vertices: vec![BezierVertex::corner(cur[0], cur[1])], closed: false });
        } else if out.last()?.closed {
            out.push(BezierPath { vertices: vec![BezierVertex::corner(cur[0], cur[1])], closed: false });
        }
        let path = out.last_mut()?;
        let mirror = |c: Option<(bool, [f64; 2])>, cubic: bool| match c {
            Some((k, c)) if k == cubic => [2.0 * cur[0] - c[0], 2.0 * cur[1] - c[1]],
            _ => cur,
        };
        let mut next = None;
        match up {
            'M' => {}
            'L' | 'H' | 'V' => {
                let to = match up {
                    'H' => [lex.number()? + base[0], cur[1]],
                    'V' => [cur[0], lex.number()? + base[1]],
                    _ => point(&mut lex)?,
                };
                path.vertices.push(BezierVertex::corner(to[0], to[1]));
                cur = to;
            }
            'C' | 'S' => {
                let c1 = if up == 'C' { point(&mut lex)? } else { mirror(ctrl, true) };
                let (c2, to) = (point(&mut lex)?, point(&mut lex)?);
                curve(path, c1, c2, to);
                next = Some((true, c2));
                cur = to;
            }
            'Q' | 'T' => {
                let q = if up == 'Q' { point(&mut lex)? } else { mirror(ctrl, false) };
                let to = point(&mut lex)?;
                let third = |p: [f64; 2]| [p[0] + (q[0] - p[0]) * 2.0 / 3.0, p[1] + (q[1] - p[1]) * 2.0 / 3.0];
                curve(path, third(cur), third(to), to);
                next = Some((false, q));
                cur = to;
            }
            'A' => {
                let (r, deg) = ([lex.number()?, lex.number()?], lex.number()?);
                let (large, sweep) = (lex.flag()?, lex.flag()?);
                let to = point(&mut lex)?;
                arc(path, cur, r, deg, large, sweep, to);
                cur = to;
            }
            'Z' => {
                path.closed = true;
                let closes = path.vertices.last().is_some_and(|v| (v.pos[0] - start[0]).hypot(v.pos[1] - start[1]) < 1e-6);
                if path.vertices.len() > 1 && closes && let Some(last) = path.vertices.pop() {
                    path.vertices[0].in_tangent = last.in_tangent;
                }
                cur = start;
            }
            _ => return None,
        }
        ctrl = next;
        cmd = match lex.command() {
            Some(c) => c,
            None if lex.0.is_empty() || up == 'Z' => return Some(()),
            None if cmd == 'M' => 'L',
            None if cmd == 'm' => 'l',
            None => cmd,
        };
    }
}

fn rounded(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> BezierPath {
    if rx <= 0.0 || ry <= 0.0 {
        return BezierPath::rect(x, y, w, h);
    }
    let e = BezierPath::ellipse(0.0, 0.0, rx, ry).vertices;
    // Each ellipse quadrant point becomes the end of one corner and the start of the next edge.
    let corners = [([x + w - rx, y + ry], 0, 1), ([x + w - rx, y + h - ry], 1, 2), ([x + rx, y + h - ry], 2, 3), ([x + rx, y + ry], 3, 0)];
    let mut vertices = Vec::with_capacity(8);
    for (c, a, b) in corners {
        let at = |v: BezierVertex| [c[0] + v.pos[0], c[1] + v.pos[1]];
        vertices.push(BezierVertex::new(at(e[a]), [0.0; 2], e[a].out_tangent));
        vertices.push(BezierVertex::new(at(e[b]), e[b].in_tangent, [0.0; 2]));
    }
    BezierPath { vertices, closed: true }
}

const INHERITED: [&str; 13] = [
    "color", "fill", "fill-opacity", "fill-rule", "stroke", "stroke-width", "stroke-opacity", "stroke-linecap",
    "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray", "stroke-dashoffset", "visibility",
];

struct Walk<'a, 'd> {
    dom: &'a Dom<'d>,
    uid: &'a mut dyn FnMut() -> u64,
    out: Vec<ShapeItem>,
}

/// Front-first shape groups for `markup` fitted into `rect`, whose top-left sits at `origin`.
pub(super) fn shapes(markup: &str, rect: &HfRect, origin: [f64; 2], current: Rgba, uid: &mut dyn FnMut() -> u64) -> Vec<ShapeItem> {
    let dom = Dom::parse(markup);
    let Some((root, svg)) = dom.elements().find(|(_, n)| n.tag.eq_ignore_ascii_case("svg")) else { return Vec::new() };
    let size = |a: &str, d: f64| svg.value(a).and_then(number).filter(|v| *v > 0.0).unwrap_or(d);
    let attr = |a: &str| svg.attrs.iter().find(|x| x.name.eq_ignore_ascii_case(a)).map(|x| x.value.as_str());
    let view = attr("viewBox").map(numbers).filter(|v| v.len() == 4 && v[2] > 0.0 && v[3] > 0.0);
    let view = view.unwrap_or_else(|| vec![0.0, 0.0, size("width", rect.width), size("height", rect.height)]);
    let (sx, sy) = (rect.width / view[2].max(1e-9), rect.height / view[3].max(1e-9));
    let aspect = attr("preserveAspectRatio").unwrap_or("xMidYMid meet");
    let [sx, sy] = match aspect {
        a if a.contains("none") => [sx, sy],
        a if a.contains("slice") => [sx.max(sy); 2],
        _ => [sx.min(sy); 2],
    };
    let align = |axis: &str| if aspect.contains(&format!("{axis}Min")) { 0.0 } else if aspect.contains(&format!("{axis}Max")) { 1.0 } else { 0.5 };
    let m = [
        sx, 0.0, 0.0, sy,
        origin[0] + (rect.width - view[2] * sx) * align("x") - view[0] * sx,
        origin[1] + (rect.height - view[3] * sy) * align("Y") - view[1] * sy,
    ];
    let mut walk = Walk { dom: &dom, uid, out: Vec::new() };
    walk.node(root, m, &Css::new(), 1.0, current, 0);
    walk.out.reverse();
    walk.out
}

impl Walk<'_, '_> {
    fn node(&mut self, n: usize, m: Affine, parent: &Css, opacity: f64, current: Rgba, depth: usize) {
        let dom = self.dom;
        let node = &dom.nodes[n];
        let tag = node.tag.to_ascii_lowercase();
        let skipped = ["defs", "clippath", "mask", "symbol", "marker", "pattern", "style", "title", "desc", "script"];
        if node.kind != NodeKind::Element || depth > 64 || skipped.contains(&tag.as_str()) {
            return;
        }
        let mut css: Css = parent.iter().filter(|(k, _)| INHERITED.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        css.extend(node.attrs.iter().filter(|a| a.name != "style").map(|a| (a.name.clone(), a.value.trim().to_owned())));
        for d in node.value("style").map(|s| parse_decls(s, false)).unwrap_or_default() {
            css.insert(d.name, d.value);
        }
        if css.get("display").is_some_and(|v| v == "none") {
            return;
        }
        let ratio = |k: &str| css.get(k).and_then(|v| css::length(v, 1.0, 1.0)).unwrap_or(1.0).clamp(0.0, 1.0);
        // The root's opacity and transform belong to the element itself, not to its content.
        let opacity = if depth == 0 { opacity } else { opacity * ratio("opacity") };
        let m = if depth == 0 { m } else { mul(m, transform(css.get("transform").map_or("", String::as_str))) };
        let num = |k: &str| css.get(k).and_then(|v| number(v));
        let get = |k: &str| num(k).unwrap_or(0.0);
        let mut paths = match tag.as_str() {
            "path" => path_data(css.get("d").map_or("", String::as_str)),
            "rect" if get("width") > 0.0 && get("height") > 0.0 => {
                let (w, h) = (get("width"), get("height"));
                let rx = num("rx").or(num("ry")).unwrap_or(0.0).clamp(0.0, w / 2.0);
                let ry = num("ry").or(num("rx")).unwrap_or(0.0).clamp(0.0, h / 2.0);
                vec![rounded(get("x"), get("y"), w, h, rx, ry)]
            }
            "circle" if get("r") > 0.0 => vec![BezierPath::ellipse(get("cx"), get("cy"), get("r"), get("r"))],
            "ellipse" if get("rx") > 0.0 && get("ry") > 0.0 => vec![BezierPath::ellipse(get("cx"), get("cy"), get("rx"), get("ry"))],
            "line" => {
                let vertices = vec![BezierVertex::corner(get("x1"), get("y1")), BezierVertex::corner(get("x2"), get("y2"))];
                vec![BezierPath { vertices, closed: false }]
            }
            "polyline" | "polygon" => {
                let v = numbers(css.get("points").map_or("", String::as_str));
                let vertices = v.as_chunks::<2>().0.iter().map(|p| BezierVertex::corner(p[0], p[1])).collect();
                vec![BezierPath { vertices, closed: tag == "polygon" }]
            }
            "svg" | "g" | "a" => {
                for child in dom.children(n) {
                    self.node(child, m, &css, opacity, current, depth + 1);
                }
                return;
            }
            _ => return,
        };
        paths.retain(|p| p.vertices.len() > 1);
        if paths.is_empty() || css.get("visibility").is_some_and(|v| v == "hidden") {
            return;
        }
        let current = css.get("color").and_then(|c| css::color(c)).unwrap_or(current);
        let paint = |k: &str, default: Option<Rgba>| match css.get(k).map(String::as_str) {
            None => default,
            Some("none") => None,
            Some(v) if v.eq_ignore_ascii_case("currentcolor") => Some(current),
            Some(v) => split_top(v, char::is_whitespace).iter().find_map(|t| css::color(t)).or_else(|| self.first_stop(v)),
        };
        let filled = paint("fill", Some([0.0, 0.0, 0.0, 1.0])).filter(|_| tag != "line");
        let stroked = paint("stroke", None);
        let scale = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let word = |k: &str| css.get(k).map_or("", String::as_str);
        let mut dashes: Vec<f64> = numbers(word("stroke-dasharray")).iter().map(|v| v * scale).collect();
        if dashes.len() % 2 == 1 {
            dashes.extend_from_within(..);
        }
        // The engine winds round join/cap discs against the stroke body, which cuts holes where they
        // overlap, so round corners and ends are drawn as separate discs over a bevelled stroke.
        let (round_join, round_cap) = (word("stroke-linejoin") == "round", word("stroke-linecap") == "round");
        let mut discs: Vec<[f64; 2]> = Vec::new();
        let mut items: Vec<ShapeItem> = Vec::new();
        for mut path in paths {
            for v in &mut path.vertices {
                let dir = |t: [f64; 2]| [m[0] * t[0] + m[2] * t[1], m[1] * t[0] + m[3] * t[1]];
                let p = dir(v.pos);
                *v = BezierVertex::new([p[0] + m[4], p[1] + m[5]], dir(v.in_tangent), dir(v.out_tangent));
            }
            if stroked.is_some() && dashes.is_empty() {
                let last = path.vertices.len() - 1;
                let end = |i: usize| !path.closed && (i == 0 || i == last);
                let round = path.vertices.iter().enumerate().filter(|(i, _)| if end(*i) { round_cap } else { round_join });
                discs.extend(round.map(|(_, v)| v.pos));
            }
            let path = prop((self.uid)(), "Path", PropValue::Path(path));
            items.push(ShapeItem::Path { uid: (self.uid)(), name: tag.clone(), enabled: true, path, reversed: false });
        }
        let mut dots: Vec<ShapeItem> = Vec::new();
        if let Some(c) = stroked {
            let pen = Pen {
                width: num("stroke-width").unwrap_or(1.0).max(0.0) * scale,
                color: [c[0], c[1], c[2], c[3] * ratio("stroke-opacity") * opacity],
                cap: match word("stroke-linecap") { "square" => LineCap::Projecting, _ => LineCap::Butt },
                join: match word("stroke-linejoin") { "round" | "bevel" => LineJoin::Bevel, _ => LineJoin::Miter },
                miter: num("stroke-miterlimit").unwrap_or(4.0),
                dashes, dash_offset: get("stroke-dashoffset") * scale,
            };
            items.push(stroke(self.uid, &pen));
            for at in discs {
                let size = prop((self.uid)(), "Size", PropValue::Vec2([pen.width; 2]));
                let position = prop((self.uid)(), "Position", PropValue::Vec2(at));
                dots.push(ShapeItem::Ellipse { uid: (self.uid)(), name: "Round".to_owned(), enabled: true, size, position, reversed: false });
            }
            if !dots.is_empty() {
                dots.push(fill(self.uid, &Paint::Solid(pen.color), 1.0, FillRule::NonZero, [0.0; 2]));
            }
        }
        if let Some(c) = filled {
            let rule = if word("fill-rule") == "evenodd" { FillRule::EvenOdd } else { FillRule::NonZero };
            items.push(fill(self.uid, &Paint::Solid(c), ratio("fill-opacity") * opacity, rule, [0.0; 2]));
        }
        let name = node.value("id").unwrap_or(&tag).to_owned();
        let id = (self.uid)();
        self.out.push(group(id, &name, items));
        if !dots.is_empty() {
            let id = (self.uid)();
            self.out.push(group(id, &format!("{name} round"), dots));
        }
    }

    /// Paint servers are approximated by their first stop colour.
    fn first_stop(&self, value: &str) -> Option<Rgba> {
        let id = value.strip_prefix("url(")?.trim_end_matches(')').trim_matches(['"', '\'']).strip_prefix('#')?;
        let (n, _) = self.dom.elements().find(|(_, n)| n.value("id") == Some(id))?;
        let stop = &self.dom.nodes[self.dom.children(n).find(|c| self.dom.nodes[*c].tag == "stop")?];
        let decls = stop.value("style").map(|s| parse_decls(s, false)).unwrap_or_default();
        let styled = decls.iter().find(|d| d.name == "stop-color").map(|d| d.value.as_str());
        css::color(styled.or_else(|| stop.value("stop-color"))?)
    }
}
