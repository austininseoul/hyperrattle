//! CSS value parsing: lengths, `calc()`, gradients, shadows, filters, transforms.
use super::color::{format_color, parse_color};
use super::{BgImage, ColorStop, Dim, FilterFn, LenPct, Rgba, Shadow, TransformParts};

const MAX_CALC_DEPTH: u32 = 32;

/// Context for resolving relative units.
#[derive(Clone, Copy, Debug)]
pub struct UnitCtx {
    pub font_size: f64,
    pub root_font_size: f64,
    pub viewport: (f64, f64),
    pub current_color: Rgba,
}

impl Default for UnitCtx {
    fn default() -> Self {
        Self { font_size: 16.0, root_font_size: 16.0, viewport: (1920.0, 1080.0), current_color: [0.0, 0.0, 0.0, 1.0] }
    }
}

/// Splits on `sep` at paren/bracket/quote depth 0, trimming parts. `sep == ' '` splits on any whitespace run.
pub fn split_top_level(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    if s.trim().is_empty() {
        return parts;
    }
    let (mut depth, mut quote, mut escaped, mut start) = (0usize, None::<char>, false, 0usize);
    let mut push = |from: usize, to: usize| {
        let part = s.get(from..to).unwrap_or("").trim();
        if sep != ' ' || !part.is_empty() {
            parts.push(part.to_string());
        }
    };
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ if depth == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) => {
                    push(start, i);
                    start = i + c.len_utf8();
                }
                _ => {}
            }
        }
    }
    push(start, s.len());
    parts
}

/// Length of the numeric prefix of `s` (sign, digits, fraction, exponent).
fn number_len(s: &str) -> usize {
    let b = s.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    while digit(i) {
        i += 1;
    }
    if b.get(i) == Some(&b'.') && digit(i + 1) {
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
    i
}

fn split_number(s: &str) -> Option<(f64, &str)> {
    let (num, unit) = s.split_at_checked(number_len(s))?;
    let v: f64 = num.parse().ok()?;
    v.is_finite().then_some((v, unit))
}

fn unit_len(v: f64, unit: &str, ctx: &UnitCtx) -> Option<LenPct> {
    let (vw, vh) = ctx.viewport;
    let px = match unit {
        "%" => return Some(LenPct::pct(v / 100.0)),
        "px" => v,
        "em" => v * ctx.font_size,
        "rem" => v * ctx.root_font_size,
        "ch" | "ex" => v * ctx.font_size * 0.5,
        "vw" | "svw" | "dvw" | "lvw" => v * vw / 100.0,
        "vh" | "svh" | "dvh" | "lvh" => v * vh / 100.0,
        "vmin" => v * vw.min(vh) / 100.0,
        "vmax" => v * vw.max(vh) / 100.0,
        "pt" => v * 4.0 / 3.0,
        "pc" => v * 16.0,
        "in" => v * 96.0,
        "cm" => v * 96.0 / 2.54,
        "mm" => v * 96.0 / 25.4,
        _ => return None,
    };
    Some(LenPct::px(px))
}

#[derive(Clone, Copy)]
enum Calc {
    Num(f64),
    Len(LenPct),
}

struct CalcParser<'a> {
    rest: &'a str,
    ctx: &'a UnitCtx,
}

impl CalcParser<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(c) {
            Some(r) => {
                self.rest = r;
                true
            }
            None => false,
        }
    }

    fn sum(&mut self, depth: u32) -> Option<Calc> {
        let mut acc = self.product(depth)?;
        loop {
            let sign = if self.eat('+') {
                1.0
            } else if self.eat('-') {
                -1.0
            } else {
                return Some(acc);
            };
            acc = match (acc, self.product(depth)?) {
                (Calc::Num(a), Calc::Num(b)) => Calc::Num(a + sign * b),
                (a, b) => {
                    let (a, b) = (as_len(a)?, as_len(b)?);
                    Calc::Len(LenPct { px: a.px + sign * b.px, pct: a.pct + sign * b.pct })
                }
            };
        }
    }

    fn product(&mut self, depth: u32) -> Option<Calc> {
        let mut acc = self.factor(depth)?;
        loop {
            if self.eat('*') {
                acc = match (acc, self.factor(depth)?) {
                    (Calc::Num(a), Calc::Num(b)) => Calc::Num(a * b),
                    (Calc::Num(k), Calc::Len(l)) | (Calc::Len(l), Calc::Num(k)) => {
                        Calc::Len(LenPct { px: l.px * k, pct: l.pct * k })
                    }
                    _ => return None,
                };
            } else if self.eat('/') {
                let Calc::Num(k) = self.factor(depth)? else { return None };
                if k == 0.0 {
                    return None;
                }
                acc = match acc {
                    Calc::Num(a) => Calc::Num(a / k),
                    Calc::Len(l) => Calc::Len(LenPct { px: l.px / k, pct: l.pct / k }),
                };
            } else {
                return Some(acc);
            }
        }
    }

    fn factor(&mut self, depth: u32) -> Option<Calc> {
        if depth >= MAX_CALC_DEPTH {
            return None;
        }
        if self.eat('(') {
            let v = self.sum(depth + 1)?;
            return self.eat(')').then_some(v);
        }
        let name_len = self.rest.find(|c: char| !(c.is_ascii_alphabetic() || c == '-')).unwrap_or(0);
        if name_len > 0 && self.rest.get(name_len..).is_some_and(|r| r.starts_with('(')) {
            let (name, tail) = self.rest.split_at_checked(name_len)?;
            self.rest = tail.get(1..)?;
            let mut args = vec![self.sum(depth + 1)?];
            while self.eat(',') {
                args.push(self.sum(depth + 1)?);
            }
            if !self.eat(')') {
                return None;
            }
            return self.apply(name, &args);
        }
        let n = number_len(self.rest);
        let (num, tail) = self.rest.split_at_checked(n)?;
        let v: f64 = num.parse().ok()?;
        let unit_end = tail.find(|c: char| !(c.is_ascii_alphabetic() || c == '%')).unwrap_or(tail.len());
        let (unit, rest) = tail.split_at_checked(unit_end)?;
        self.rest = rest;
        if unit.is_empty() { Some(Calc::Num(v)) } else { unit_len(v, unit, self.ctx).map(Calc::Len) }
    }

    fn apply(&self, name: &str, args: &[Calc]) -> Option<Calc> {
        let key = |c: &Calc| match c {
            Calc::Num(n) => *n,
            Calc::Len(l) => l.resolve(self.ctx.viewport.0),
        };
        let min = |a: Calc, b: Calc| if key(&b) < key(&a) { b } else { a };
        let max = |a: Calc, b: Calc| if key(&b) > key(&a) { b } else { a };
        match (name, args) {
            ("calc", [v]) => Some(*v),
            ("min", _) => args.iter().copied().reduce(min),
            ("max", _) => args.iter().copied().reduce(max),
            ("clamp", &[lo, v, hi]) => Some(max(lo, min(v, hi))),
            _ => None,
        }
    }
}

fn as_len(c: Calc) -> Option<LenPct> {
    match c {
        Calc::Len(l) => Some(l),
        Calc::Num(0.0) => Some(LenPct::ZERO),
        Calc::Num(_) => None,
    }
}

/// `12px`, `1.5em`, `50%`, `10vw`, `calc(100% - 20px)`, `min()/max()/clamp()`, unitless `0`.
pub fn parse_len(s: &str, ctx: &UnitCtx) -> Option<LenPct> {
    let s = s.trim().to_ascii_lowercase();
    let len = if s.ends_with(')') {
        let mut p = CalcParser { rest: &s, ctx };
        let v = p.factor(0)?;
        if !p.rest.trim().is_empty() {
            return None;
        }
        as_len(v)?
    } else {
        match split_number(&s)? {
            (0.0, "") => LenPct::ZERO,
            (v, unit) => unit_len(v, unit, ctx)?,
        }
    };
    (len.px.is_finite() && len.pct.is_finite()).then_some(len)
}

pub fn parse_dim(s: &str, ctx: &UnitCtx) -> Option<Dim> {
    let s = s.trim();
    Some(match s.to_ascii_lowercase().as_str() {
        "auto" => Dim::Auto,
        "min-content" => Dim::MinContent,
        "max-content" => Dim::MaxContent,
        "fit-content" => Dim::FitContent,
        _ => Dim::Len(parse_len(s, ctx)?),
    })
}

/// Degrees from `45deg`, `0.5turn`, `1rad`, `100grad`, or a bare number.
pub fn parse_angle(s: &str) -> Option<f64> {
    let s = s.trim().to_ascii_lowercase();
    let (v, unit) = split_number(&s)?;
    Some(match unit {
        "" | "deg" => v,
        "turn" => v * 360.0,
        "rad" => v.to_degrees(),
        "grad" => v * 0.9,
        _ => return None,
    })
}

/// Seconds from `300ms` / `1.2s`.
pub fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().to_ascii_lowercase();
    match split_number(&s)? {
        (v, "s") => Some(v),
        (v, "ms") => Some(v / 1000.0),
        (0.0, "") => Some(0.0),
        _ => None,
    }
}

/// A colour token, resolving `currentColor` (also inside `color-mix()`).
fn color_in(s: &str, ctx: &UnitCtx) -> Option<Rgba> {
    let lower = s.to_ascii_lowercase();
    if lower == "currentcolor" {
        Some(ctx.current_color)
    } else if lower.contains("currentcolor") {
        parse_color(&lower.replace("currentcolor", &format_color(ctx.current_color)))
    } else {
        parse_color(&lower)
    }
}

/// `<position>` tokens (keywords, lengths, `right 10px bottom 5%`) to `[x, y]`.
pub fn parse_position(tokens: &[String], ctx: &UnitCtx) -> Option<[LenPct; 2]> {
    let lower: Vec<String> = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
    let keyword = |k: &str| match k {
        "left" | "top" => Some(LenPct::ZERO),
        "right" | "bottom" => Some(LenPct::pct(1.0)),
        "center" => Some(LenPct::pct(0.5)),
        _ => None,
    };
    let value = |t: &str| keyword(t).or_else(|| parse_len(t, ctx));
    let center = LenPct::pct(0.5);
    match lower.as_slice() {
        [a] if a == "top" || a == "bottom" => Some([center, value(a)?]),
        [a] => Some([value(a)?, center]),
        [a, b] => {
            if a == "top" || a == "bottom" || b == "left" || b == "right" {
                Some([value(b)?, value(a)?])
            } else {
                Some([value(a)?, value(b)?])
            }
        }
        _ if lower.len() <= 4 => {
            let mut out = [center; 2];
            let mut iter = lower.iter().peekable();
            while let Some(word) = iter.next() {
                let base = keyword(word)?;
                let offset = iter.peek().and_then(|t| parse_len(t, ctx));
                if offset.is_some() {
                    iter.next();
                }
                let o = offset.unwrap_or_default();
                let far = word == "right" || word == "bottom";
                let sign = if far { -1.0 } else { 1.0 };
                let v = LenPct { px: base.px + sign * o.px, pct: base.pct + sign * o.pct };
                match word.as_str() {
                    "left" | "right" => out[0] = v,
                    "top" | "bottom" => out[1] = v,
                    _ => {}
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn color_stops(args: &[String], conic: bool, ctx: &UnitCtx) -> Option<Vec<ColorStop>> {
    let position = |t: &str| {
        let angle = if conic && !t.ends_with('%') { parse_angle(t) } else { None };
        angle.map(|a| LenPct::pct(a / 360.0)).or_else(|| parse_len(t, ctx))
    };
    let mut stops = Vec::new();
    for arg in args {
        let mut color = None;
        let mut positions = Vec::new();
        for token in split_top_level(arg, ' ') {
            match position(&token) {
                Some(p) => positions.push(p),
                None => color = Some(color_in(&token, ctx)?),
            }
        }
        // A position without a colour is an interpolation hint.
        let Some(color) = color else { continue };
        if positions.is_empty() {
            stops.push(ColorStop { color, pos: None });
        } else {
            stops.extend(positions.into_iter().take(2).map(|p| ColorStop { color, pos: Some(p) }));
        }
    }
    (!stops.is_empty()).then_some(stops)
}

/// `BgImage::Conic` has no repeat flag, so the period is unrolled over the full turn.
fn unroll_conic(stops: Vec<ColorStop>) -> Vec<ColorStop> {
    const MAX_STOPS: usize = 1024;
    let n = stops.len();
    let mut pos: Vec<Option<f64>> = stops.iter().map(|s| s.pos.map(|p| p.pct)).collect();
    if let Some(first) = pos.first_mut() {
        first.get_or_insert(0.0);
    }
    if let Some(last) = pos.last_mut() {
        last.get_or_insert(1.0);
    }
    let mut filled: Vec<f64> = Vec::with_capacity(n);
    let mut prev = 0.0f64;
    for (i, p) in pos.iter().enumerate() {
        let v = match p {
            Some(v) if i == 0 => *v,
            Some(v) => v.max(prev),
            None => {
                let next = pos.iter().enumerate().skip(i).find_map(|(j, q)| q.map(|q| (j, q)));
                let (j, q) = next.unwrap_or((n, 1.0));
                prev + (q.max(prev) - prev) / (j - i + 1) as f64
            }
        };
        filled.push(v);
        prev = v;
    }
    let (Some(&first), Some(&last)) = (filled.first(), filled.last()) else { return stops };
    let period = last - first;
    if period < 0.002 {
        return stops;
    }
    let mut out = Vec::new();
    let mut shift = -(first / period).ceil() * period;
    while first + shift < 1.0 && out.len() + n <= MAX_STOPS {
        out.extend(stops.iter().zip(&filled).map(|(s, p)| ColorStop { color: s.color, pos: Some(LenPct::pct(p + shift)) }));
        shift += period;
    }
    out
}

/// Gradient functions and `url(...)`.
pub fn parse_bg_image(s: &str, ctx: &UnitCtx) -> Option<BgImage> {
    let s = s.trim();
    let (name, rest) = s.split_once('(')?;
    let body = rest.strip_suffix(')')?;
    let name = name.trim().to_ascii_lowercase();
    if name == "url" {
        return Some(BgImage::Url(body.trim().trim_matches(['"', '\'']).to_string()));
    }
    let (name, legacy) = match name.strip_prefix("-webkit-") {
        Some(n) => (n, true),
        None => (name.as_str(), false),
    };
    let (name, repeating) = match name.strip_prefix("repeating-") {
        Some(n) => (n, true),
        None => (name, false),
    };
    let args = split_top_level(body, ',');
    let head: Vec<String> = split_top_level(args.first()?, ' ').iter().map(|t| t.to_ascii_lowercase()).collect();
    let has_config = !head.iter().any(|t| color_in(t, ctx).is_some());
    let stop_args = args.get(usize::from(has_config)..)?;
    let head = if has_config { head.as_slice() } else { &[] };
    let at = head.iter().position(|t| t == "at");
    let (shape, place) = head.split_at_checked(at.unwrap_or(head.len()))?;
    let center = match place.get(1..) {
        Some(tokens) => parse_position(tokens, ctx)?,
        None => [LenPct::pct(0.5); 2],
    };
    match name {
        "linear-gradient" => {
            let mut angle_deg = 180.0;
            let mut corner = None;
            let to = head.first().is_some_and(|t| t == "to");
            let sides = head.get(usize::from(to)..)?;
            let has = |side: &str| sides.iter().any(|t| t == side);
            let x = f64::from(i8::from(has("right")) - i8::from(has("left")));
            let y = f64::from(i8::from(has("bottom")) - i8::from(has("top")));
            if x != 0.0 || y != 0.0 {
                // Legacy prefixed syntax names the starting side rather than the destination.
                let (x, y) = if legacy && !to { (-x, -y) } else { (x, y) };
                angle_deg = f64::atan2(x, -y).to_degrees().rem_euclid(360.0);
                if x != 0.0 && y != 0.0 {
                    corner = Some([x, y]);
                }
            } else if let Some(first) = head.first() {
                let a = parse_angle(first)?;
                angle_deg = if legacy { (90.0 - a).rem_euclid(360.0) } else { a };
            }
            Some(BgImage::Linear { angle_deg, corner, stops: color_stops(stop_args, false, ctx)?, repeating })
        }
        "radial-gradient" => {
            let mut circle = None;
            let mut extent = "farthest-corner".to_string();
            let mut radii = Vec::new();
            for token in shape {
                match token.as_str() {
                    "circle" => circle = Some(true),
                    "ellipse" => circle = Some(false),
                    "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner" => extent.clone_from(token),
                    "cover" => extent = "farthest-corner".to_string(),
                    "contain" => extent = "closest-side".to_string(),
                    _ => radii.push(parse_len(token, ctx)?),
                }
            }
            let size = match radii.as_slice() {
                [] => None,
                [r] => Some([*r, *r]),
                [x, y, ..] => Some([*x, *y]),
            };
            let circle = circle.unwrap_or(radii.len() == 1);
            let stops = color_stops(stop_args, false, ctx)?;
            Some(BgImage::Radial { circle, extent, size, center, stops, repeating })
        }
        "conic-gradient" => {
            let from_deg = match shape {
                [from, angle] if from == "from" => parse_angle(angle)?,
                _ => 0.0,
            };
            let mut stops = color_stops(stop_args, true, ctx)?;
            if repeating {
                stops = unroll_conic(stops);
            }
            Some(BgImage::Conic { from_deg, center, stops })
        }
        _ => None,
    }
}

fn parse_shadow(s: &str, ctx: &UnitCtx) -> Option<Shadow> {
    let mut lengths = Vec::with_capacity(4);
    let mut color = ctx.current_color;
    let mut inset = false;
    for token in split_top_level(s, ' ') {
        if token.eq_ignore_ascii_case("inset") {
            inset = true;
        } else if let Some(l) = parse_len(&token, ctx) {
            lengths.push(l.px);
        } else {
            color = color_in(&token, ctx)?;
        }
    }
    let (dx, dy, blur, spread) = match *lengths.as_slice() {
        [x, y] => (x, y, 0.0, 0.0),
        [x, y, b] => (x, y, b, 0.0),
        [x, y, b, s] => (x, y, b, s),
        _ => return None,
    };
    Some(Shadow { dx, dy, blur: blur.max(0.0), spread, color, inset })
}

/// Comma separated `box-shadow` / `text-shadow`.
pub fn parse_shadows(s: &str, ctx: &UnitCtx) -> Vec<Shadow> {
    split_top_level(s, ',').iter().filter_map(|p| parse_shadow(p, ctx)).collect()
}

/// `name(args) name(args)` pairs with lowercased names; stops at the first malformed entry.
fn functions(mut s: &str) -> Vec<(String, &str)> {
    let mut out = Vec::new();
    while let Some((name, rest)) = s.split_once('(') {
        let mut depth = 1usize;
        let close = rest.bytes().position(|b| {
            match b {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        let Some(close) = close else { break };
        let (Some(args), Some(tail)) = (rest.get(..close), rest.get(close + 1..)) else { break };
        out.push((name.trim().to_ascii_lowercase(), args.trim()));
        s = tail;
    }
    out
}

pub fn parse_filters(s: &str, ctx: &UnitCtx) -> Vec<FilterFn> {
    let amount = |a: &str| {
        if a.is_empty() {
            return Some(1.0);
        }
        let v = match split_number(a)? {
            (v, "") => v,
            (v, "%") => v / 100.0,
            _ => match parse_len(a, ctx) {
                Some(l) if l.px == 0.0 => l.pct,
                _ => return None,
            },
        };
        Some(v.max(0.0))
    };
    functions(s)
        .into_iter()
        .filter_map(|(name, a)| {
            Some(match name.as_str() {
                "blur" => FilterFn::Blur(if a.is_empty() { 0.0 } else { parse_len(a, ctx)?.px.max(0.0) }),
                "brightness" => FilterFn::Brightness(amount(a)?),
                "contrast" => FilterFn::Contrast(amount(a)?),
                "saturate" => FilterFn::Saturate(amount(a)?),
                "hue-rotate" => FilterFn::HueRotate(if a.is_empty() { 0.0 } else { parse_angle(a)? }),
                "grayscale" => FilterFn::Grayscale(amount(a)?.min(1.0)),
                "sepia" => FilterFn::Sepia(amount(a)?.min(1.0)),
                "invert" => FilterFn::Invert(amount(a)?.min(1.0)),
                "opacity" => FilterFn::Opacity(amount(a)?.min(1.0)),
                "drop-shadow" => FilterFn::DropShadow(parse_shadow(a, ctx)?),
                _ => return None,
            })
        })
        .collect()
}

type Mat = [[f64; 4]; 4];

const IDENTITY: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

#[derive(Clone, Copy)]
enum Op {
    /// px, width fraction, height fraction, z px.
    Translate(LenPct, LenPct, f64),
    Scale(f64, f64),
    /// Axis 0 = x, 1 = y, 2 = z; degrees.
    Rotate(usize, f64),
    Skew(f64, f64),
    Matrix(Mat),
}

/// Rodrigues rotation about a unit axis.
fn axis_rotation([x, y, z]: [f64; 3], deg: f64) -> Mat {
    let (s, c) = deg.to_radians().sin_cos();
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn transform_op(name: &str, args: &[String], ctx: &UnitCtx) -> Option<Op> {
    let arg = |i: usize| args.get(i).map(String::as_str);
    let len = |i: usize| arg(i).map_or(Some(LenPct::ZERO), |a| parse_len(a, ctx));
    let angle = |i: usize| arg(i).map_or(Some(0.0), parse_angle);
    let num = |i: usize| {
        let (v, unit) = split_number(arg(i)?)?;
        match unit {
            "" => Some(v),
            "%" => Some(v / 100.0),
            _ => None,
        }
    };
    let zero = LenPct::ZERO;
    Some(match name {
        "translate" => Op::Translate(len(0)?, len(1)?, 0.0),
        "translatex" => Op::Translate(len(0)?, zero, 0.0),
        "translatey" => Op::Translate(zero, len(0)?, 0.0),
        "translatez" => Op::Translate(zero, zero, len(0)?.px),
        "translate3d" => Op::Translate(len(0)?, len(1)?, len(2)?.px),
        "scale" => {
            let x = num(0)?;
            Op::Scale(x, num(1).unwrap_or(x))
        }
        "scale3d" => Op::Scale(num(0)?, num(1)?),
        "scalex" => Op::Scale(num(0)?, 1.0),
        "scaley" => Op::Scale(1.0, num(0)?),
        "rotate" | "rotatez" => Op::Rotate(2, angle(0)?),
        "rotatex" => Op::Rotate(0, angle(0)?),
        "rotatey" => Op::Rotate(1, angle(0)?),
        "rotate3d" => {
            let v = [num(0)?, num(1)?, num(2)?];
            let norm = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            if norm == 0.0 {
                return None;
            }
            let v = v.map(|c| c / norm);
            let a = angle(3)?;
            match v {
                [x, 0.0, 0.0] => Op::Rotate(0, a * x),
                [0.0, y, 0.0] => Op::Rotate(1, a * y),
                [0.0, 0.0, z] => Op::Rotate(2, a * z),
                _ => Op::Matrix(axis_rotation(v, a)),
            }
        }
        "skew" => Op::Skew(angle(0)?, angle(1)?),
        "skewx" => Op::Skew(angle(0)?, 0.0),
        "skewy" => Op::Skew(0.0, angle(0)?),
        "matrix" => {
            let mut m = IDENTITY;
            [m[0][0], m[1][0], m[0][1], m[1][1], m[0][3], m[1][3]] = [num(0)?, num(1)?, num(2)?, num(3)?, num(4)?, num(5)?];
            Op::Matrix(m)
        }
        "matrix3d" => {
            if args.len() != 16 {
                return None;
            }
            let mut m = IDENTITY;
            for i in 0..16 {
                // Column-major.
                *m.get_mut(i % 4)?.get_mut(i / 4)? = num(i)?;
            }
            Op::Matrix(m)
        }
        _ => return None,
    })
}

fn mul(a: &Mat, b: &Mat) -> Mat {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

/// Whether the ops already follow translate, rotate(z, y, x), skew, scale order, so parts are exact.
fn in_canonical_order(ops: &[Op]) -> bool {
    let (mut rank, mut uniform_scale_only, mut skewed) = (0, true, false);
    for op in ops {
        let next = match *op {
            Op::Translate(..) => 0,
            Op::Rotate(axis, _) => 3 - axis,
            Op::Skew(..) => 4,
            Op::Scale(..) => 5,
            Op::Matrix(_) => return false,
        };
        // A uniform 2D scale commutes with a z rotation.
        if next < rank && !(next == 1 && rank == 5 && uniform_scale_only) {
            return false;
        }
        match *op {
            Op::Scale(x, y) => uniform_scale_only &= x == y,
            Op::Skew(..) if skewed => return false,
            Op::Skew(..) => skewed = true,
            _ => {}
        }
        rank = rank.max(next);
    }
    true
}

fn accumulate(ops: &[Op], out: &mut TransformParts) {
    for op in ops {
        match *op {
            Op::Translate(x, y, z) => {
                out.x += x.px;
                out.x_percent += x.pct * 100.0;
                out.y += y.px;
                out.y_percent += y.pct * 100.0;
                out.z += z;
            }
            Op::Scale(x, y) => {
                out.scale_x *= x;
                out.scale_y *= y;
            }
            Op::Rotate(0, a) => out.rotation_x += a,
            Op::Rotate(1, a) => out.rotation_y += a,
            Op::Rotate(_, a) => out.rotation += a,
            Op::Skew(x, y) => {
                out.skew_x += x;
                out.skew_y += y;
            }
            Op::Matrix(_) => {}
        }
    }
}

/// Multiplies the list out and decomposes it as `translate * rotateZYX * skewX * scale`.
fn compose(ops: &[Op], out: &mut TransformParts) {
    let mut m = IDENTITY;
    // Translation contributed by width / height percentages; cross-axis terms are not representable.
    let (mut by_width, mut by_height) = (0.0, 0.0);
    for op in ops {
        let mut t = IDENTITY;
        match *op {
            Op::Translate(x, y, z) => {
                [t[0][3], t[1][3], t[2][3]] = [x.px, y.px, z];
                by_width += m[0][0] * x.pct;
                by_height += m[1][1] * y.pct;
            }
            Op::Scale(x, y) => [t[0][0], t[1][1]] = [x, y],
            Op::Rotate(axis, a) => {
                let mut v = [0.0; 3];
                if let Some(c) = v.get_mut(axis) {
                    *c = 1.0;
                }
                t = axis_rotation(v, a);
            }
            Op::Skew(x, y) => [t[0][1], t[1][0]] = [x.to_radians().tan(), y.to_radians().tan()],
            Op::Matrix(mat) => t = mat,
        }
        m = mul(&m, &t);
    }
    [out.x, out.y, out.z] = [m[0][3], m[1][3], m[2][3]];
    out.x_percent = by_width * 100.0;
    out.y_percent = by_height * 100.0;
    if m[3][2] < 0.0 && out.perspective == 0.0 {
        out.perspective = -1.0 / m[3][2];
    }
    let col = |c: usize| [m[0][c], m[1][c], m[2][c]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b) = (col(0), col(1));
    if m[2][0].abs() < 1e-9 && m[2][1].abs() < 1e-9 && m[0][2].abs() < 1e-9 && m[1][2].abs() < 1e-9 {
        let sx = a[0].hypot(a[1]);
        if sx == 0.0 {
            out.scale_x = 0.0;
            out.scale_y = b[0].hypot(b[1]);
            return;
        }
        let sy = (a[0] * b[1] - a[1] * b[0]) / sx;
        out.scale_x = sx;
        out.scale_y = sy;
        out.rotation = a[1].atan2(a[0]).to_degrees();
        if sy != 0.0 {
            out.skew_x = (dot(a, b) / sx / sy).atan().to_degrees();
        }
        return;
    }
    let sx = dot(a, a).sqrt();
    if sx == 0.0 {
        out.scale_x = 0.0;
        return;
    }
    let u = a.map(|v| v / sx);
    let shear = dot(u, b);
    let ortho: [f64; 3] = std::array::from_fn(|i| b[i] - shear * u[i]);
    let sy = dot(ortho, ortho).sqrt();
    if sy == 0.0 {
        out.scale_y = 0.0;
        return;
    }
    let v = ortho.map(|c| c / sy);
    let w2 = u[0] * v[1] - u[1] * v[0];
    out.scale_x = sx;
    out.scale_y = sy;
    out.skew_x = (shear / sy).atan().to_degrees();
    out.rotation_y = (-u[2]).clamp(-1.0, 1.0).asin().to_degrees();
    out.rotation_x = v[2].atan2(w2).to_degrees();
    out.rotation = u[1].atan2(u[0]).to_degrees();
}

/// Decomposes a `transform` list (incl. `matrix()`/`matrix3d()`) into GSAP-style parts.
/// Percentage translations map to `x_percent` / `y_percent`.
pub fn parse_transform(s: &str, ctx: &UnitCtx) -> TransformParts {
    let mut out = TransformParts::default();
    let mut ops = Vec::new();
    for (name, args) in functions(s) {
        let args = split_top_level(&args.to_ascii_lowercase(), ',');
        if name == "perspective" {
            if let Some(p) = args.first().and_then(|a| parse_len(a, ctx)) {
                out.perspective = p.px;
            }
        } else if let Some(op) = transform_op(&name, &args, ctx) {
            ops.push(op);
        }
    }
    if in_canonical_order(&ops) {
        accumulate(&ops, &mut out);
    } else {
        compose(&ops, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> UnitCtx {
        UnitCtx { font_size: 20.0, ..UnitCtx::default() }
    }

    fn len(s: &str) -> Option<(f64, f64)> {
        parse_len(s, &ctx()).map(|l| (l.px, l.pct))
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn lengths_and_calc() {
        assert_eq!(len("1.5em"), Some((30.0, 0.0)));
        assert_eq!(len("10vw"), Some((192.0, 0.0)));
        assert_eq!(len("1e2px"), Some((100.0, 0.0)));
        assert_eq!(len("calc(100% - 20px)"), Some((-20.0, 1.0)));
        assert_eq!(len("calc((2em + 10px) * 2 / 4)"), Some((25.0, 0.0)));
        assert_eq!(len("min(50%, 400px)"), Some((400.0, 0.0)));
        assert_eq!(len("clamp(10px, 5vw, 50px)"), Some((50.0, 0.0)));
        assert_eq!(len("0"), Some((0.0, 0.0)));
        for bad in ["12", "px", "calc(1px +)", "calc(1px / 0)", "1px)"] {
            assert_eq!(len(bad), None, "{bad}");
        }
        assert_eq!(parse_len(&format!("calc({}1px{})", "(".repeat(5000), ")".repeat(5000)), &ctx()), None);
    }

    #[test]
    fn split_respects_nesting() {
        assert_eq!(split_top_level("a(1, 2), 'x,y', b", ','), ["a(1, 2)", "'x,y'", "b"]);
        assert_eq!(split_top_level("  1px   rgb(0 0 0) ", ' '), ["1px", "rgb(0 0 0)"]);
    }

    #[test]
    fn linear_corner_and_double_positions() {
        let Some(BgImage::Linear { angle_deg, corner, stops, repeating }) =
            parse_bg_image("repeating-linear-gradient(to top right, red 0 10px, currentColor)", &ctx())
        else {
            panic!("not linear")
        };
        assert_eq!((angle_deg, corner, repeating, stops.len()), (45.0, Some([1.0, -1.0]), true, 3));
        assert_eq!(stops[1].pos, Some(LenPct::px(10.0)));
        assert_eq!(stops[2].color, ctx().current_color);
    }

    #[test]
    fn radial_conic_url() {
        let Some(BgImage::Radial { circle, size, center, .. }) =
            parse_bg_image("radial-gradient(circle 40px at right 25%, #000, #fff)", &ctx())
        else {
            panic!("not radial")
        };
        assert!(circle);
        assert_eq!(size, Some([LenPct::px(40.0); 2]));
        assert_eq!(center, [LenPct::pct(1.0), LenPct::pct(0.25)]);
        let Some(BgImage::Conic { from_deg, stops, .. }) =
            parse_bg_image("conic-gradient(from 0.25turn, red 90deg, blue 50%)", &ctx())
        else {
            panic!("not conic")
        };
        assert_eq!((from_deg, stops[0].pos), (90.0, Some(LenPct::pct(0.25))));
        assert_eq!(parse_bg_image("url(\"a (1).png\")", &ctx()), Some(BgImage::Url("a (1).png".into())));
    }

    #[test]
    fn shadows_any_order() {
        let s = parse_shadows("inset red 1px 2px 3px 4px, 5px 6px", &ctx());
        assert_eq!(s.len(), 2);
        assert!(s[0].inset);
        assert_eq!((s[0].spread, s[0].color), (4.0, [1.0, 0.0, 0.0, 1.0]));
        assert_eq!((s[1].dx, s[1].dy, s[1].color), (5.0, 6.0, ctx().current_color));
    }

    #[test]
    fn filters() {
        let f = parse_filters("blur(4px) brightness(120%) hue-rotate(0.5turn) grayscale()", &ctx());
        assert_eq!(
            f,
            [FilterFn::Blur(4.0), FilterFn::Brightness(1.2), FilterFn::HueRotate(180.0), FilterFn::Grayscale(1.0)]
        );
    }

    #[test]
    fn canonical_transform_keeps_exact_parts() {
        let t = parse_transform("translate(-50%, 10px) rotate(720deg) scale(2, 3)", &ctx());
        assert_eq!((t.x_percent, t.y, t.rotation, t.scale_x, t.scale_y), (-50.0, 10.0, 720.0, 2.0, 3.0));
        assert_eq!(parse_transform("none", &ctx()), TransformParts::default());
    }

    #[test]
    fn order_dependent_transforms_compose() {
        let t = parse_transform("rotate(90deg) translate(100px)", &ctx());
        assert!(near(t.x, 0.0) && near(t.y, 100.0) && near(t.rotation, 90.0), "{t:?}");
        let t = parse_transform("scale(2) translate(10px, 5px)", &ctx());
        assert!(near(t.x, 20.0) && near(t.y, 10.0) && near(t.scale_y, 2.0), "{t:?}");
    }

    #[test]
    fn matrices_decompose() {
        let t = parse_transform("matrix(0, 2, -2, 0, 7, 8)", &ctx());
        assert!(near(t.rotation, 90.0) && near(t.scale_x, 2.0) && near(t.scale_y, 2.0) && near(t.x, 7.0), "{t:?}");
        let t = parse_transform("rotateX(30deg) rotateY(20deg)", &ctx());
        let u = parse_transform("rotateY(20deg) rotateX(30deg)", &ctx());
        assert!(near(u.rotation_x, 30.0) && near(u.rotation_y, 20.0), "{u:?}");
        assert!(!near(t.rotation, 0.0), "{t:?}");
    }
}
