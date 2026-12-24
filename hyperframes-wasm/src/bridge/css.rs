//! CSS colours, gradients, borders and shadows in the engine's display-referred sRGB floats.

use rattlefx_engine::model::{GradientKind, GradientStop};

use super::parse::{degrees, number, split_top};

pub(crate) type Rgba = [f64; 4];

const NAMED: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc \
bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 \
cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c \
cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 \
darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 \
darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkslategrey 2f4f4f \
darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dimgrey 696969 \
dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc \
ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 \
hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 \
lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 \
lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa \
lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 \
limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd \
mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a \
mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 \
navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 \
orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 \
peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 \
rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee \
sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 slategrey 708090 snow fffafa \
springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee \
wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32";

fn hex(s: &str) -> Option<Rgba> {
    let v: Vec<f64> = s.chars().map(|c| c.to_digit(16).map(f64::from)).collect::<Option<_>>()?;
    let at = |i: usize| if v.len() < 6 { v[i] / 15.0 } else { (v[i * 2] * 16.0 + v[i * 2 + 1]) / 255.0 };
    match v.len() {
        3 | 6 => Some([at(0), at(1), at(2), 1.0]),
        4 | 8 => Some([at(0), at(1), at(2), at(3)]),
        _ => None,
    }
}

pub(crate) fn color(s: &str) -> Option<Rgba> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(h) = s.strip_prefix('#') {
        return hex(h);
    }
    if s == "transparent" {
        return Some([0.0; 4]);
    }
    let Some((name, args)) = s.split_once('(') else {
        let mut words = NAMED.split(' ');
        while let Some(name) = words.next() {
            let value = words.next()?;
            if name == s {
                return hex(value);
            }
        }
        return None;
    };
    let args = split_top(args.strip_suffix(')')?, |c| c.is_whitespace() || c == ',' || c == '/');
    let part = |i: usize, full: f64| {
        let v = *args.get(i)?;
        match v.strip_suffix('%') {
            Some(p) => number(p).map(|p| p / 100.0),
            None => number(v).map(|v| v / full),
        }
        .map(|v| v.clamp(0.0, 1.0))
    };
    let a = if args.len() > 3 { part(3, 1.0)? } else { 1.0 };
    match name {
        "rgb" | "rgba" => Some([part(0, 255.0)?, part(1, 255.0)?, part(2, 255.0)?, a]),
        "hsl" | "hsla" => {
            let (h, s, l) = (degrees(args.first()?)?.rem_euclid(360.0), part(1, 100.0)?, part(2, 100.0)?);
            let f = |n: f64| {
                let k = (n + h / 30.0) % 12.0;
                l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
            };
            Some([f(0.0), f(8.0), f(4.0), a])
        }
        _ => None,
    }
}

/// px, %, em and rem lengths.
pub(crate) fn length(s: &str, basis: f64, font: f64) -> Option<f64> {
    let s = s.trim();
    if let Some(v) = s.strip_suffix('%') {
        return number(v).map(|v| v / 100.0 * basis);
    }
    if let Some(v) = s.strip_suffix("rem") {
        return number(v).map(|v| v * 16.0);
    }
    if let Some(v) = s.strip_suffix("em") {
        return number(v).map(|v| v * font);
    }
    number(s)
}

pub(crate) struct Shadow {
    pub offset: [f64; 2],
    pub blur: f64,
    pub color: Rgba,
}

/// First non-inset shadow of a `box-shadow` / `text-shadow` list.
pub(crate) fn shadow(s: &str, font: f64, current: Rgba) -> Option<Shadow> {
    split_top(s, |c| c == ',').into_iter().find_map(|one| {
        let tokens = split_top(one, char::is_whitespace);
        if tokens.contains(&"inset") {
            return None;
        }
        let px: Vec<f64> = tokens.iter().filter_map(|t| length(t, 0.0, font)).collect();
        let color = tokens.iter().find_map(|t| color(t)).unwrap_or(current);
        Some(Shadow { offset: [*px.first()?, *px.get(1)?], blur: px.get(2).copied().unwrap_or(0.0).max(0.0), color })
    })
}

/// `<width> <style> <color>` in any order; `None` when nothing is drawn.
pub(crate) fn border(s: &str, font: f64, current: Rgba) -> Option<(f64, Rgba, bool)> {
    let tokens = split_top(s, char::is_whitespace);
    let styled = tokens.iter().any(|t| {
        matches!(*t, "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "outset" | "inset")
    });
    let width = tokens.iter().find_map(|t| match *t {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        t => length(t, 0.0, font),
    });
    let width = width.unwrap_or(3.0);
    let color = tokens.iter().find_map(|t| color(t)).unwrap_or(current);
    let dashed = tokens.iter().any(|t| matches!(*t, "dashed" | "dotted"));
    (styled && width > 0.0 && color[3] > 0.0).then_some((width, color, dashed))
}

pub(crate) struct Gradient {
    pub kind: GradientKind,
    /// Start and end in px from the box's top-left corner; stop offsets run 0..1 between them.
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub stops: Vec<GradientStop>,
}

pub(crate) enum Paint {
    Solid(Rgba),
    Gradient(Gradient),
}

/// Background layers of a `w` x `h` box, front first. `url()` layers are skipped.
pub(crate) fn paints(s: &str, w: f64, h: f64, font: f64) -> Vec<Paint> {
    let layers = split_top(s, |c| c == ',');
    layers
        .into_iter()
        .filter_map(|layer| {
            let tokens = split_top(layer, char::is_whitespace);
            let grad = tokens.iter().find_map(|t| gradient(t, w, h, font)).map(Paint::Gradient);
            grad.or_else(|| tokens.iter().find_map(|t| color(t)).filter(|c| c[3] > 0.0).map(Paint::Solid))
        })
        .collect()
}

fn position(tokens: &[&str], w: f64, h: f64, font: f64) -> [f64; 2] {
    let mut at = [None, None];
    for t in tokens {
        match *t {
            "left" => at[0] = Some(0.0),
            "right" => at[0] = Some(w),
            "top" => at[1] = Some(0.0),
            "bottom" => at[1] = Some(h),
            "center" => {}
            t => {
                let axis = usize::from(at[0].is_some() || (tokens.len() > 1 && tokens[0] == "center" && t == tokens[1]));
                at[axis] = length(t, if axis == 0 { w } else { h }, font);
            }
        }
    }
    [at[0].unwrap_or(w / 2.0), at[1].unwrap_or(h / 2.0)]
}

pub(crate) fn gradient(s: &str, w: f64, h: f64, font: f64) -> Option<Gradient> {
    let (name, args) = s.split_once('(')?;
    let kind = match name {
        "linear-gradient" => GradientKind::Linear,
        "radial-gradient" => GradientKind::Radial,
        _ => return None,
    };
    let args = split_top(args.strip_suffix(')')?, |c| c == ',');
    let is_stop = |a: &str| split_top(a, char::is_whitespace).iter().any(|t| color(t).is_some());
    let (head, body) = match args.split_first()? {
        (first, rest) if !is_stop(first) => (*first, rest),
        _ => ("", &args[..]),
    };
    let head = split_top(head, char::is_whitespace);
    let (mut start, mut end);
    match kind {
        GradientKind::Linear => {
            let has = |k: &str| f64::from(u8::from(head.contains(&k)));
            let dir = if head.first() == Some(&"to") {
                let (x, y) = (has("right") - has("left"), has("bottom") - has("top"));
                // Corner keywords aim so that the 50% line runs through the other two corners.
                if x != 0.0 && y != 0.0 { [x * h, y * w] } else { [x, y] }
            } else {
                let a = head.first().and_then(|a| degrees(a)).unwrap_or(180.0).to_radians();
                [a.sin(), -a.cos()]
            };
            let n = dir[0].hypot(dir[1]).max(1e-9);
            let dir = [dir[0] / n, dir[1] / n];
            let half = (w * dir[0].abs() + h * dir[1].abs()) / 2.0;
            start = [w / 2.0 - dir[0] * half, h / 2.0 - dir[1] * half];
            end = [w / 2.0 + dir[0] * half, h / 2.0 + dir[1] * half];
        }
        GradientKind::Radial => {
            let at = head.iter().position(|t| *t == "at").unwrap_or(head.len());
            start = position(head.get(at + 1..).unwrap_or(&[]), w, h, font);
            let (dx, dy) = ([start[0].abs(), (w - start[0]).abs()], [start[1].abs(), (h - start[1]).abs()]);
            let explicit = head[..at].iter().find_map(|t| length(t, w, font));
            let radius = explicit.unwrap_or_else(|| {
                if head.contains(&"closest-side") {
                    dx[0].min(dx[1]).min(dy[0]).min(dy[1])
                } else if head.contains(&"farthest-side") {
                    dx[0].max(dx[1]).max(dy[0]).max(dy[1])
                } else if head.contains(&"closest-corner") {
                    dx[0].min(dx[1]).hypot(dy[0].min(dy[1]))
                } else {
                    dx[0].max(dx[1]).hypot(dy[0].max(dy[1]))
                }
            });
            end = [start[0] + radius.max(0.01), start[1]];
        }
    }
    let len = (end[0] - start[0]).hypot(end[1] - start[1]).max(1e-6);
    let mut raw: Vec<(Option<f64>, Rgba)> = Vec::new();
    for stop in body {
        let tokens = split_top(stop, char::is_whitespace);
        let Some(c) = tokens.iter().find_map(|t| color(t)) else { continue };
        let mut at = tokens.iter().filter_map(|t| length(t, len, font)).map(|v| v / len).peekable();
        if at.peek().is_none() {
            raw.push((None, c));
        }
        raw.extend(at.map(|v| (Some(v), c)));
    }
    let stops = resolve_stops(raw)?;
    // The engine evaluates 0..1 only, so move the line's ends onto the outermost stops.
    let (lo, hi) = (stops.first()?.offset, stops.last()?.offset);
    let lo = if kind == GradientKind::Radial { 0.0 } else { lo };
    let stops = if hi - lo > 1e-6 {
        let d = [end[0] - start[0], end[1] - start[1]];
        end = [start[0] + d[0] * hi, start[1] + d[1] * hi];
        start = [start[0] + d[0] * lo, start[1] + d[1] * lo];
        stops.into_iter().map(|s| GradientStop { offset: (s.offset - lo) / (hi - lo), ..s }).collect()
    } else {
        stops
    };
    Some(Gradient { kind, start, end, stops: premultiplied(&stops) })
}

/// CSS stop fix-up: missing positions spread evenly, positions never decrease.
fn resolve_stops(mut raw: Vec<(Option<f64>, Rgba)>) -> Option<Vec<GradientStop>> {
    raw.first_mut()?.0.get_or_insert(0.0);
    raw.last_mut()?.0.get_or_insert(1.0);
    let mut out: Vec<GradientStop> = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        let prev = out.last().map_or(f64::NEG_INFINITY, |s| s.offset);
        let offset = raw[i].0.unwrap_or_else(|| {
            let next = raw[i..].iter().enumerate().find_map(|(n, s)| s.0.map(|v| (n, v.max(prev))));
            next.map_or(prev, |(n, v)| prev + (v - prev) / (n + 1) as f64)
        });
        out.push(GradientStop { offset: offset.max(prev), color: raw[i].1 });
    }
    Some(out)
}

/// The engine interpolates straight alpha, CSS premultiplied: add stops where the two differ.
fn premultiplied(stops: &[GradientStop]) -> Vec<GradientStop> {
    let mut out = Vec::with_capacity(stops.len());
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let steps = if a.color[3] == b.color[3] || a.color[..3] == b.color[..3] { 1 } else { 8 };
        for i in 0..=steps {
            let t = f64::from(i) / f64::from(steps);
            let alpha = a.color[3] + (b.color[3] - a.color[3]) * t;
            let rgb = |c: usize| {
                if steps == 1 {
                    return if i == 0 { a.color[c] } else { b.color[c] };
                }
                if alpha <= 0.0 {
                    return if a.color[3] <= 0.0 { b.color[c] } else { a.color[c] };
                }
                (a.color[c] * a.color[3] * (1.0 - t) + b.color[c] * b.color[3] * t) / alpha
            };
            out.push(GradientStop { offset: a.offset + (b.offset - a.offset) * t, color: [rgb(0), rgb(1), rgb(2), alpha] });
        }
    }
    if out.is_empty() { stops.to_vec() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Rgba, b: Rgba) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
    }

    #[test]
    fn color_syntaxes() {
        for (s, want) in [
            ("#f80", [1.0, 0.5333, 0.0, 1.0]), ("#ff000080", [1.0, 0.0, 0.0, 0.50196]),
            ("rgba(255, 0, 51, .5)", [1.0, 0.0, 0.2, 0.5]), ("rgb(0 255 0 / 25%)", [0.0, 1.0, 0.0, 0.25]),
            ("hsl(120, 100%, 25%)", [0.0, 0.5, 0.0, 1.0]), ("YellowGreen", [0.6039, 0.8039, 0.1961, 1.0]),
        ] {
            assert!(color(s).is_some_and(|c| close(c, want)), "{s}: {:?}", color(s));
        }
        assert!(color("solid").is_none() && color("#é1").is_none() && color("rgb(").is_none());
    }

    #[test]
    fn gradient_geometry_and_stops() {
        let g = gradient("linear-gradient(to right, red 25%, white, blue 75%)", 200.0, 100.0, 16.0).unwrap();
        assert!((g.start[0] - 50.0).abs() < 1e-9 && (g.end[0] - 150.0).abs() < 1e-9);
        assert!(g.stops.iter().any(|s| s.offset == 0.5 && s.color == [1.0; 4]));
        let g = gradient("linear-gradient(white, transparent)", 10.0, 10.0, 16.0).unwrap();
        assert!(g.stops.iter().all(|s| s.color[0] == 1.0), "transparent must not darken: {:?}", g.stops);
    }
}
