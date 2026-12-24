//! Easing functions and their decomposition into cubic Bezier segments.

use std::f64::consts::{PI, TAU};

use rattlefx_engine::model::property::{eval_cubic_1d, solve_cubic_bezier_x};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    In,
    Out,
    InOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepJump {
    Start,
    End,
    None,
    Both,
}

/// Seekable easing curve mapping progress `0..=1` to eased progress.
#[derive(Clone, Debug, PartialEq)]
pub enum Ease {
    Linear,
    /// Keep the start value until the end (`steps(1, end)` equivalent).
    Hold,
    PowIn(f64),
    PowOut(f64),
    PowInOut(f64),
    CubicBezier(f64, f64, f64, f64),
    Sine(Dir),
    Expo(Dir),
    Circ(Dir),
    Back(Dir, f64),
    /// Amplitude, period.
    Elastic(Dir, f64, f64),
    Bounce(Dir),
    Steps(u32, StepJump),
    /// Linear ratio, power, yoyo mode.
    Slow(f64, f64, bool),
    /// Piecewise-linear `(time, value)` points.
    Points(Vec<(f64, f64)>),
    /// Contiguous cubic pieces (`CustomEase`).
    Path(Vec<EaseSegment>),
    /// HyperFrames Studio `spring(bounce)`.
    SpringBounce(f64),
    /// Mass, stiffness, damping; time is normalised to the settling duration.
    Spring(f64, f64, f64),
}

/// One cubic segment in normalised (time, value) space, representable by a pair of engine Bezier keys.
/// Control points are `(t0 + x1*(t1-t0), y1)` and `(t0 + x2*(t1-t0), y2)` with `x1, x2` in `0..=1` relative to
/// the segment and `y*` absolute eased values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EaseSegment {
    pub t0: f64,
    pub v0: f64,
    pub t1: f64,
    pub v1: f64,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub hold: bool,
}

impl EaseSegment {
    pub fn line(t0: f64, v0: f64, t1: f64, v1: f64) -> Self {
        let d = (v1 - v0) / 3.0;
        Self { t0, v0, t1, v1, x1: 1.0 / 3.0, y1: v0 + d, x2: 2.0 / 3.0, y2: v1 - d, hold: false }
    }

    pub fn is_linear(&self) -> bool {
        let d = self.v1 - self.v0;
        !self.hold
            && (self.y1 - self.v0 - d * self.x1).abs() < 1e-9
            && (self.y2 - self.v0 - d * self.x2).abs() < 1e-9
    }

    pub fn eval(&self, t: f64) -> f64 {
        if self.hold {
            return self.v0;
        }
        let u = (t - self.t0) / (self.t1 - self.t0).max(1e-12);
        eval_cubic_1d(solve_cubic_bezier_x(u, self.x1, self.x2), self.v0, self.y1, self.y2, self.v1)
    }
}

fn directed(dir: Dir, t: f64, ease_in: impl Fn(f64) -> f64) -> f64 {
    match dir {
        Dir::In => ease_in(t),
        Dir::Out => 1.0 - ease_in(1.0 - t),
        Dir::InOut if t < 0.5 => ease_in(t * 2.0) / 2.0,
        Dir::InOut => 1.0 - ease_in((1.0 - t) * 2.0) / 2.0,
    }
}

fn bounce_out(p: f64) -> f64 {
    const N: f64 = 7.5625;
    let (c, base) = if p < 1.0 / 2.75 {
        (0.0, 0.0)
    } else if p < 2.0 / 2.75 {
        (1.5, 0.75)
    } else if p < 2.5 / 2.75 {
        (2.25, 0.9375)
    } else {
        (2.625, 0.984_375)
    };
    N * (p - c / 2.75).powi(2) + base
}

fn elastic_out(p: f64, amplitude: f64, period: f64) -> f64 {
    if p >= 1.0 {
        return 1.0;
    }
    let a = amplitude.max(1.0);
    let w = TAU / (period / amplitude.clamp(1e-3, 1.0));
    let shift = (1.0 / a).asin() / w;
    a * 2f64.powf(-10.0 * p) * ((p - shift) * w).sin() + 1.0
}

fn slow(p: f64, ratio: f64, power: f64, yoyo: bool) -> f64 {
    let pow = if ratio >= 1.0 { 0.0 } else { power };
    let p1 = (1.0 - ratio) / 2.0;
    let r = p + (0.5 - p) * pow;
    if p < p1 {
        let q = 1.0 - p / p1;
        if yoyo { 1.0 - q * q } else { r - q.powi(4) * r }
    } else if p > p1 + ratio {
        let q = (p - p1 - ratio) / p1;
        if yoyo { 1.0 - q * q } else { r + (p - r) * q.powi(4) }
    } else if yoyo {
        1.0
    } else {
        r
    }
}

fn spring_raw(t: f64, m: f64, k: f64, c: f64) -> f64 {
    let w0 = (k / m).sqrt();
    let z = c / (2.0 * (k * m).sqrt());
    let s = spring_settle(w0, z) * t;
    if z < 1.0 {
        let wd = w0 * (1.0 - z * z).sqrt();
        1.0 - (-z * w0 * s).exp() * ((wd * s).cos() + z * w0 / wd * (wd * s).sin())
    } else {
        let root = (z * z - 1.0).sqrt();
        if root < 1e-4 {
            return 1.0 - (-w0 * s).exp() * (1.0 + w0 * s);
        }
        let (r1, r2) = (-w0 * (z - root), -w0 * (z + root));
        1.0 - (r2 * (r1 * s).exp() - r1 * (r2 * s).exp()) / (r2 - r1)
    }
}

fn spring_settle(w0: f64, z: f64) -> f64 {
    let rate = if z < 1.0 { z * w0 } else { w0 * (z - (z * z - 1.0).sqrt()) };
    7.0 / rate.max(1e-6)
}

fn at_points(p: &[(f64, f64)], t: f64) -> f64 {
    let i = p.partition_point(|q| q.0 <= t);
    match (i.checked_sub(1).and_then(|j| p.get(j)), p.get(i)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0).max(1e-12),
        (Some(a), None) | (None, Some(a)) => a.1,
        _ => t,
    }
}

/// Fits cubics (time handles at thirds) through `f` over `[a, b]`, bisecting until within 0.001.
fn fit(f: &dyn Fn(f64) -> f64, a: f64, b: f64, depth: u32, out: &mut Vec<EaseSegment>) {
    let at = |u: f64| f(a + (b - a) * u);
    let (f0, f1, f2, f3) = (at(0.0), at(1.0 / 3.0), at(2.0 / 3.0), at(1.0));
    let seg = EaseSegment {
        t0: a,
        v0: f0,
        t1: b,
        v1: f3,
        x1: 1.0 / 3.0,
        y1: (-5.0 * f0 + 18.0 * f1 - 9.0 * f2 + 2.0 * f3) / 6.0,
        x2: 2.0 / 3.0,
        y2: (2.0 * f0 - 9.0 * f1 + 18.0 * f2 - 5.0 * f3) / 6.0,
        hold: false,
    };
    let good = [0.04, 0.12, 0.22, 0.45, 0.55, 0.78, 0.88, 0.96]
        .iter()
        .all(|&u| (eval_cubic_1d(u, f0, seg.y1, seg.y2, f3) - at(u)).abs() < 0.001);
    if good || depth == 0 {
        out.push(seg);
    } else {
        let mid = (a + b) / 2.0;
        fit(f, a, mid, depth - 1, out);
        fit(f, mid, b, depth - 1, out);
    }
}

fn nums(s: &str) -> Vec<f64> {
    s.split([',', ' ']).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).filter(|v: &f64| v.is_finite()).collect()
}

fn parse_path(s: &str) -> Option<Ease> {
    let mut toks: Vec<String> = Vec::new();
    let mut num = String::new();
    for c in s.chars() {
        let exp = num.ends_with(['e', 'E']);
        let continues = c.is_ascii_digit() || (c == '.' && !num.contains('.')) || (c == 'e' && !num.is_empty()) || (c == '-' && (num.is_empty() || exp));
        if continues {
            num.push(c);
            continue;
        }
        if !num.is_empty() {
            toks.push(std::mem::take(&mut num));
        }
        if c == '-' || c == '.' {
            num.push(c);
        } else if c.is_ascii_alphabetic() {
            toks.push(c.to_string());
        }
    }
    if !num.is_empty() {
        toks.push(num);
    }
    let (mut cmd, mut i) = ('M', 0);
    let mut cur = (0.0, 0.0);
    let mut ctrl = cur;
    let mut start = None;
    let mut curves: Vec<[(f64, f64); 4]> = Vec::new();
    while i < toks.len() {
        if let Some(c) = toks.get(i).and_then(|t| t.chars().next()).filter(char::is_ascii_alphabetic) {
            cmd = c;
            i += 1;
            continue;
        }
        let n = match cmd.to_ascii_uppercase() {
            'M' | 'L' => 2,
            'H' | 'V' => 1,
            'S' => 4,
            'C' => 6,
            _ => return None,
        };
        let a: Vec<f64> = toks.get(i..i + n)?.iter().map(|t| t.parse().ok()).collect::<Option<_>>()?;
        i += n;
        let o = if cmd.is_ascii_lowercase() { cur } else { (0.0, 0.0) };
        let p = |k: usize| Some((o.0 + a.get(k)?, o.1 + a.get(k + 1)?));
        let from = cur;
        let line = |to: (f64, f64)| {
            let (dx, dy) = ((to.0 - from.0) / 3.0, (to.1 - from.1) / 3.0);
            [from, (from.0 + dx, from.1 + dy), (to.0 - dx, to.1 - dy), to]
        };
        let curve = match cmd.to_ascii_uppercase() {
            'M' => {
                cur = p(0)?;
                ctrl = cur;
                start.get_or_insert(cur);
                cmd = if cmd == 'm' { 'l' } else { 'L' };
                continue;
            }
            'L' => line(p(0)?),
            'H' => line((o.0 + a.first()?, cur.1)),
            'V' => line((cur.0, o.1 + a.first()?)),
            'S' => [cur, (2.0 * cur.0 - ctrl.0, 2.0 * cur.1 - ctrl.1), p(0)?, p(2)?],
            _ => [cur, p(0)?, p(2)?, p(4)?],
        };
        (ctrl, cur) = (curve[2], curve[3]);
        curves.push(curve);
    }
    let s0 = start?;
    let w = cur.0 - s0.0;
    let h = if (cur.1 - s0.1).abs() < 1e-9 { 1.0 } else { cur.1 - s0.1 };
    if w <= 1e-9 {
        return None;
    }
    let segs: Vec<EaseSegment> = curves
        .iter()
        .filter(|c| c[3].0 - c[0].0 > 1e-9)
        .map(|c| {
            let (x, d) = (c[0].0, c[3].0 - c[0].0);
            let y = |k: usize| (c[k].1 - s0.1) / h;
            EaseSegment {
                t0: (x - s0.0) / w,
                v0: y(0),
                t1: (c[3].0 - s0.0) / w,
                v1: y(3),
                x1: ((c[1].0 - x) / d).clamp(0.0, 1.0),
                y1: y(1),
                x2: ((c[2].0 - x) / d).clamp(0.0, 1.0),
                y2: y(2),
                hold: false,
            }
        })
        .collect();
    (!segs.is_empty()).then_some(Ease::Path(segs))
}

fn parse_linear(args: &str) -> Option<Ease> {
    let mut pts: Vec<(Option<f64>, f64)> = Vec::new();
    for item in args.split(',') {
        let (mut v, mut at) = (None, Vec::new());
        for w in item.split_whitespace() {
            match w.strip_suffix('%') {
                Some(p) => at.push(p.parse::<f64>().ok()? / 100.0),
                None => v = Some(w.parse::<f64>().ok()?),
            }
        }
        let v = v?;
        if at.is_empty() {
            pts.push((None, v));
        }
        pts.extend(at.into_iter().map(|t| (Some(t), v)));
    }
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len();
    pts.first_mut()?.0.get_or_insert(0.0);
    pts.last_mut()?.0.get_or_insert(1.0);
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(n);
    for (i, &(t, v)) in pts.iter().enumerate() {
        let prev = out.last().map_or(0.0, |p| p.0);
        let t = t.unwrap_or_else(|| {
            let next = pts.iter().enumerate().skip(i).find_map(|(j, p)| p.0.map(|t| (j, t))).unwrap_or((n - 1, 1.0));
            prev + (next.1 - prev) / (next.0 - i + 1) as f64
        });
        out.push((t.max(prev), v));
    }
    Some(Ease::Points(out))
}

fn rough(args: &str) -> Ease {
    let get = |key: &str| {
        let rest = args.split_once(key)?.1.trim_start_matches([':', ' ']);
        rest.split([',', '}']).next()?.trim().parse::<f64>().ok()
    };
    let n = get("points").unwrap_or(20.0).clamp(1.0, 200.0) as usize;
    let strength = get("strength").unwrap_or(1.0) * 0.4;
    let mut seed = 0x2545_f491_u32;
    let mut pts = vec![(0.0, 0.0)];
    for i in 1..n {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let t = i as f64 / n as f64;
        pts.push((t, t + (f64::from(seed) / f64::from(u32::MAX) - 0.5) * strength));
    }
    pts.push((1.0, 1.0));
    Ease::Points(pts)
}

impl Ease {
    /// GSAP names (`power2.out`, `back.inOut(1.7)`, `elastic.out(1,0.3)`, `bounce.out`, `expo.in`, `circ`,
    /// `sine`, `steps(5)`, `none`, `linear`, `slow(...)`, `rough(...)`), legacy (`Power2.easeOut`), CSS
    /// (`ease`, `ease-in-out`, `cubic-bezier(...)`, `steps(4, start)`, `linear(...)`), `spring(m,k,c)` /
    /// `spring(bounce)`, `CustomEase` SVG path data (`M0,0 C...`), and `hold`. Unknown -> `None`.
    /// A bare `steps(n)` follows GSAP (n jumps over n+1 plateaus); CSS callers pass `steps(n, end)`.
    pub fn parse(s: &str) -> Option<Ease> {
        let s = s.trim();
        if s.starts_with(['M', 'm']) && s.chars().nth(1).is_some_and(|c| !c.is_ascii_alphabetic()) {
            return parse_path(s);
        }
        let low = s.to_ascii_lowercase();
        let (head, args) = low.split_once('(').map_or((low.as_str(), ""), |(h, a)| (h, a.trim_end().trim_end_matches(')')));
        let a = nums(args);
        let arg = |i: usize, d: f64| a.get(i).copied().unwrap_or(d);
        match head.trim() {
            "ease" => return Some(Ease::CubicBezier(0.25, 0.1, 0.25, 1.0)),
            "ease-in" => return Some(Ease::CubicBezier(0.42, 0.0, 1.0, 1.0)),
            "ease-out" => return Some(Ease::CubicBezier(0.0, 0.0, 0.58, 1.0)),
            "ease-in-out" => return Some(Ease::CubicBezier(0.42, 0.0, 0.58, 1.0)),
            "hold" => return Some(Ease::Hold),
            "step-start" => return Some(Ease::Steps(1, StepJump::Start)),
            "step-end" => return Some(Ease::Steps(1, StepJump::End)),
            "linear" if !args.is_empty() => return parse_linear(args),
            "cubic-bezier" => {
                return match a[..] {
                    [x1, y1, x2, y2] => Some(Ease::CubicBezier(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2)),
                    _ => None,
                };
            }
            "steps" => {
                let n = arg(0, 1.0).clamp(1.0, 1000.0) as u32;
                let jump = match args.split(',').nth(1).map(str::trim) {
                    None | Some("jump-none" | "false" | "0") => StepJump::None,
                    Some("start" | "jump-start" | "true" | "1") => StepJump::Start,
                    Some("jump-both") => StepJump::Both,
                    _ => StepJump::End,
                };
                let bare = args.split(',').nth(1).is_none_or(|j| matches!(j.trim(), "false" | "0"));
                return Some(Ease::Steps(if bare { n + 1 } else { n }, jump));
            }
            "spring" => {
                return Some(if a.len() >= 3 {
                    Ease::Spring(arg(0, 1.0).max(1e-3), arg(1, 100.0).max(1e-3), arg(2, 10.0).max(1e-3))
                } else {
                    Ease::SpringBounce(arg(0, 0.0).clamp(0.0, 1.0))
                });
            }
            "slow" | "slow.ease" | "slow.easeout" => return Some(Ease::Slow(arg(0, 0.7).clamp(0.0, 1.0), arg(1, 0.7), args.contains("true"))),
            "rough" | "rough.ease" => return Some(rough(args)),
            _ => {}
        }
        if let [x1, y1, x2, y2] = nums(&low)[..] {
            return Some(Ease::CubicBezier(x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2));
        }
        let (name, dir) = head.trim().split_once('.').unwrap_or((head.trim(), "out"));
        let dir = match dir {
            "in" | "easein" => Dir::In,
            "out" | "easeout" | "easenone" => Dir::Out,
            "inout" | "easeinout" => Dir::InOut,
            _ => return None,
        };
        let pow = |n: f64| match dir {
            Dir::In => Ease::PowIn(n),
            Dir::Out => Ease::PowOut(n),
            Dir::InOut => Ease::PowInOut(n),
        };
        Some(match name {
            "none" | "linear" | "power0" => Ease::Linear,
            "power1" | "quad" => pow(2.0),
            "power2" | "cubic" => pow(3.0),
            "power3" | "quart" => pow(4.0),
            "power4" | "quint" | "strong" => pow(5.0),
            "sine" => Ease::Sine(dir),
            "expo" => Ease::Expo(dir),
            "circ" => Ease::Circ(dir),
            "bounce" => Ease::Bounce(dir),
            "back" => Ease::Back(dir, arg(0, 1.70158)),
            "elastic" => {
                let default = if dir == Dir::InOut && a.is_empty() { 0.45 } else { 0.3 };
                Ease::Elastic(dir, arg(0, 1.0), arg(1, default).max(0.01))
            }
            _ => return None,
        })
    }

    /// Canonical spelling accepted by [`Ease::parse`].
    pub fn to_css_or_gsap_string(&self) -> String {
        let d = |d: &Dir| match d {
            Dir::In => "in",
            Dir::Out => "out",
            Dir::InOut => "inOut",
        };
        let pow = |n: f64, dir: &str| format!("power{}.{dir}", n - 1.0);
        match self {
            Ease::Linear => "none".into(),
            Ease::Hold => "hold".into(),
            Ease::PowIn(n) => pow(*n, "in"),
            Ease::PowOut(n) => pow(*n, "out"),
            Ease::PowInOut(n) => pow(*n, "inOut"),
            Ease::CubicBezier(a, b, c, e) => format!("cubic-bezier({a}, {b}, {c}, {e})"),
            Ease::Sine(x) => format!("sine.{}", d(x)),
            Ease::Expo(x) => format!("expo.{}", d(x)),
            Ease::Circ(x) => format!("circ.{}", d(x)),
            Ease::Bounce(x) => format!("bounce.{}", d(x)),
            Ease::Back(x, o) => format!("back.{}({o})", d(x)),
            Ease::Elastic(x, a, p) => format!("elastic.{}({a},{p})", d(x)),
            Ease::Steps(n, j) => {
                let j = match j {
                    StepJump::Start => "start",
                    StepJump::End => "end",
                    StepJump::None => "jump-none",
                    StepJump::Both => "jump-both",
                };
                format!("steps({n}, {j})")
            }
            Ease::Slow(r, p, y) => format!("slow({r},{p},{y})"),
            Ease::Points(p) => {
                let items: Vec<String> = p.iter().map(|(t, v)| format!("{v} {}%", t * 100.0)).collect();
                format!("linear({})", items.join(", "))
            }
            Ease::Path(segs) => {
                let mut s = segs.first().map_or_else(String::new, |g| format!("M{},{}", g.t0, g.v0));
                for g in segs {
                    let w = g.t1 - g.t0;
                    s += &format!(" C{},{} {},{} {},{}", g.t0 + g.x1 * w, g.y1, g.t0 + g.x2 * w, g.y2, g.t1, g.v1);
                }
                s
            }
            Ease::SpringBounce(b) => format!("spring({b})"),
            Ease::Spring(m, k, c) => format!("spring({m},{k},{c})"),
        }
    }

    /// The same curve played backwards: `1 - f(1 - t)`.
    pub fn reversed(&self) -> Ease {
        let flip = |d: &Dir| match d {
            Dir::In => Dir::Out,
            Dir::Out => Dir::In,
            Dir::InOut => Dir::InOut,
        };
        match self {
            Ease::Linear | Ease::PowInOut(_) => self.clone(),
            Ease::Hold => Ease::Steps(1, StepJump::Start),
            Ease::PowIn(n) => Ease::PowOut(*n),
            Ease::PowOut(n) => Ease::PowIn(*n),
            Ease::CubicBezier(a, b, c, d) => Ease::CubicBezier(1.0 - c, 1.0 - d, 1.0 - a, 1.0 - b),
            Ease::Sine(d) => Ease::Sine(flip(d)),
            Ease::Expo(d) => Ease::Expo(flip(d)),
            Ease::Circ(d) => Ease::Circ(flip(d)),
            Ease::Bounce(d) => Ease::Bounce(flip(d)),
            Ease::Back(d, o) => Ease::Back(flip(d), *o),
            Ease::Elastic(d, a, p) => Ease::Elastic(flip(d), *a, *p),
            Ease::Steps(n, StepJump::Start) => Ease::Steps(*n, StepJump::End),
            Ease::Steps(n, StepJump::End) => Ease::Steps(*n, StepJump::Start),
            Ease::Steps(..) => self.clone(),
            Ease::Points(p) => Ease::Points(p.iter().rev().map(|(t, v)| (1.0 - t, 1.0 - v)).collect()),
            _ => Ease::Path(
                self.segments()
                    .iter()
                    .rev()
                    .map(|g| EaseSegment {
                        t0: 1.0 - g.t1,
                        v0: 1.0 - g.v1,
                        t1: 1.0 - g.t0,
                        v1: 1.0 - g.v0,
                        x1: 1.0 - g.x2,
                        y1: 1.0 - g.y2,
                        x2: 1.0 - g.x1,
                        y2: 1.0 - g.y1,
                        hold: false,
                    })
                    .collect(),
            ),
        }
    }

    pub fn eval(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::Hold => f64::from(t >= 1.0),
            Ease::PowIn(n) => t.powf(*n),
            Ease::PowOut(n) => 1.0 - (1.0 - t).powf(*n),
            Ease::PowInOut(n) => directed(Dir::InOut, t, |p| p.powf(*n)),
            Ease::CubicBezier(x1, y1, x2, y2) => eval_cubic_1d(solve_cubic_bezier_x(t, *x1, *x2), 0.0, *y1, *y2, 1.0),
            Ease::Sine(d) => directed(*d, t, |p| 1.0 - (p * PI / 2.0).cos()),
            Ease::Expo(d) => directed(*d, t, |p| 2f64.powf(10.0 * (p - 1.0)) * p + p.powi(6) * (1.0 - p)),
            Ease::Circ(d) => directed(*d, t, |p| 1.0 - (1.0 - p * p).max(0.0).sqrt()),
            Ease::Back(d, o) => directed(*d, t, |p| p * p * ((o + 1.0) * p - o)),
            Ease::Elastic(d, a, per) => directed(*d, t, |p| 1.0 - elastic_out(1.0 - p, *a, *per)),
            Ease::Bounce(d) => directed(*d, t, |p| 1.0 - bounce_out(1.0 - p)),
            Ease::Steps(n, j) => {
                let n = f64::from((*n).max(1));
                let k = (t * n + 1e-9).floor();
                match j {
                    StepJump::End => k / n,
                    StepJump::Start => (k + 1.0).min(n) / n,
                    StepJump::None => (k / (n - 1.0).max(1.0)).min(1.0),
                    StepJump::Both => (k + 1.0).min(n + 1.0) / (n + 1.0),
                }
            }
            Ease::Slow(r, p, y) => slow(t, *r, *p, *y),
            Ease::Points(p) => at_points(p, t),
            Ease::Path(segs) => segs.iter().find(|g| t < g.t1).or(segs.last()).map_or(t, |g| g.eval(t)),
            Ease::SpringBounce(b) => {
                if t >= 1.0 {
                    return 1.0;
                }
                let (decay, w) = (12.0 - b * 6.0, TAU * (1.0 + b * 1.5));
                (1.0 - (-decay * t).exp() * (w * t).cos()) / (1.0 - (-decay).exp() * w.cos())
            }
            Ease::Spring(m, k, c) => spring_raw(t, *m, *k, *c) / spring_raw(1.0, *m, *k, *c),
        }
    }

    /// Piecewise-cubic decomposition; max error 0.002 of the value range.
    pub fn segments(&self) -> Vec<EaseSegment> {
        let even = |n: usize| (0..=n).map(|i| i as f64 / n as f64).collect::<Vec<_>>();
        let breaks = match self {
            Ease::Linear => return vec![EaseSegment::line(0.0, 0.0, 1.0, 1.0)],
            Ease::Hold => return vec![EaseSegment { hold: true, ..EaseSegment::line(0.0, 0.0, 1.0, 0.0) }],
            Ease::CubicBezier(x1, y1, x2, y2) => {
                return vec![EaseSegment { x1: *x1, y1: *y1, x2: *x2, y2: *y2, ..EaseSegment::line(0.0, 0.0, 1.0, 1.0) }];
            }
            Ease::Steps(n, _) => {
                let n = (*n).max(1);
                return (0..n)
                    .map(|i| {
                        let (a, b) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
                        let v = self.eval((a + b) / 2.0);
                        EaseSegment { hold: true, ..EaseSegment::line(a, v, b, v) }
                    })
                    .collect();
            }
            Ease::Points(p) => {
                return p.windows(2).filter(|w| w[1].0 - w[0].0 > 1e-9).map(|w| EaseSegment::line(w[0].0, w[0].1, w[1].0, w[1].1)).collect();
            }
            Ease::Path(s) => return s.clone(),
            Ease::Circ(d) => {
                const K: f64 = 0.552_284_749_830_793_6;
                let arc = |t0: f64, v0: f64, s: f64, ease_in: bool| {
                    let (x1, y1, x2, y2) = if ease_in { (K, 0.0, 1.0, 1.0 - K) } else { (0.0, K, 1.0 - K, 1.0) };
                    EaseSegment { x1, y1: v0 + y1 * s, x2, y2: v0 + y2 * s, ..EaseSegment::line(t0, v0, t0 + s, v0 + s) }
                };
                return match d {
                    Dir::In => vec![arc(0.0, 0.0, 1.0, true)],
                    Dir::Out => vec![arc(0.0, 0.0, 1.0, false)],
                    Dir::InOut => vec![arc(0.0, 0.0, 0.5, true), arc(0.5, 0.5, 0.5, false)],
                };
            }
            Ease::Bounce(d) => {
                let out = [0.0, 1.0 / 2.75, 2.0 / 2.75, 2.5 / 2.75, 1.0];
                let inn = out.map(|t| 1.0 - t);
                let mut b: Vec<f64> = match d {
                    Dir::Out => out.to_vec(),
                    Dir::In => inn.to_vec(),
                    Dir::InOut => inn.iter().map(|t| t / 2.0).chain(out.iter().skip(1).map(|t| 0.5 + t / 2.0)).collect(),
                };
                b.sort_by(f64::total_cmp);
                b
            }
            Ease::Slow(r, _, _) => vec![0.0, (1.0 - r) / 2.0, (1.0 + r) / 2.0, 1.0],
            Ease::Elastic(_, _, p) => even(((4.0 / p).ceil() as usize).clamp(8, 200)),
            Ease::SpringBounce(_) => even(8),
            Ease::Spring(m, k, c) => even(((14.0 * (k * m).sqrt() / c).ceil() as usize).clamp(8, 200)),
            _ => even(2),
        };
        if matches!(self, Ease::PowIn(n) | Ease::PowOut(n) if *n <= 3.0) || matches!(self, Ease::Back(Dir::In | Dir::Out, _)) {
            let mut out = Vec::new();
            fit(&|t| self.eval(t), 0.0, 1.0, 0, &mut out);
            return out;
        }
        let mut out = Vec::new();
        for w in breaks.windows(2).filter(|w| w[1] - w[0] > 1e-9) {
            fit(&|t| self.eval(t), w[0], w[1], 7, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gsap_reference_values() {
        let at = |s: &str, t: f64| Ease::parse(s).map(|e| e.eval(t)).unwrap_or(f64::NAN);
        for (s, t, v) in [("power2", 0.5, 0.875), ("Power2.easeIn", 0.5, 0.125), ("steps(5)", 0.5, 0.6), ("steps(4, end)", 0.5, 0.5), ("steps(4,start)", 0.1, 0.25), ("back.in", 0.5, -0.0877), ("linear(0, 0.5 20%, 1)", 0.2, 0.5), ("M0,0 L0.5,1 1,1", 0.25, 0.5), ("none", 0.3, 0.3)] {
            assert!((at(s, t) - v).abs() < 1e-3, "{s}: {}", at(s, t));
        }
        assert_eq!(Ease::parse("bogus.out"), None);
    }

    #[test]
    fn segments_match_and_strings_round_trip() {
        for s in ["power1.in", "power4.inOut", "sine.inOut", "expo.out", "circ.inOut", "back.inOut(3)", "elastic.out(1,0.3)", "elastic.inOut", "bounce.inOut", "slow(0.7,0.7)", "spring(0.5)", "spring(1,100,10)", "ease", "rough", "steps(3)", "M0,0 C0.2,0 0.1,1 1,1"] {
            let e = Ease::parse(s).unwrap();
            let back = Ease::parse(&e.to_css_or_gsap_string()).unwrap();
            let segs = e.segments();
            for i in 0..997 {
                let t = i as f64 / 997.0;
                let g = segs.iter().find(|g| t < g.t1).unwrap();
                assert!((g.eval(t) - e.eval(t)).abs() < 0.004, "{s} at {t}");
                assert!((back.eval(t) - e.eval(t)).abs() < 1e-6, "{s} round trip");
            }
        }
    }
}
