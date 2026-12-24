//! Canonical keyframe tracks and their lowering onto RattleFX [`Property`] keyframes.
//!
//! # Canonical properties
//! Track values are the property's *absolute* value (never deltas):
//! - numbers: `x`, `y`, `z` (px), `xPercent`, `yPercent` (100 = own size), `scaleX`, `scaleY`,
//!   `rotation`, `rotationX`, `rotationY`, `skewX`, `skewY` (deg), `opacity` (0..1), `visible` (0/1, hold),
//!   `width`, `height`, `left`, `top` (px), `borderRadius`, `fontSize`, `letterSpacing` (px),
//!   `strokeDashoffset`, `volume`, `attr:NAME` for numeric SVG attributes, `effect:INDEX:PARAM`.
//! - colours as `#rrggbb[aa]` strings: `color`, `backgroundColor`, `borderColor`, `fill`, `stroke`.
//! - strings: `clipPath`, `filter`, `boxShadow`, `text` (hold), `attr:NAME`.
//!
//! `time` is absolute composition seconds. `easing` describes the segment *arriving* at the key
//! (GSAP semantics); it is ignored on the first key. `"hold"` keeps the previous value until the key.

use std::collections::BTreeMap;

use rattlefx_engine::model::property::{KeyInterp, Keyframe, KeyframeEase};
use rattlefx_engine::model::{PropValue, Property};
use serde_json::Value;

use crate::api::HfKeyframeSpec;
use crate::css::color::{format_color, parse_color};
use crate::dom::NodeId;
use crate::gsap::ease::{Ease, EaseSegment};

/// `(node, canonical property) -> keys sorted by time`.
pub type TrackMap = BTreeMap<(NodeId, String), Vec<HfKeyframeSpec>>;

/// Maps any CSS / GSAP / engine alias onto canonical names (`translateX`->`x`, `rotate`->`rotation`,
/// `background-color`->`backgroundColor`, `autoAlpha`->`opacity`, `scale` -> both axes, ...).
/// Unknown names are returned camel-cased.
pub fn canonical_property(name: &str) -> Vec<String> {
    if name.starts_with("--") || name.starts_with("attr:") || name.starts_with("effect:") {
        return vec![name.to_string()];
    }
    let mut camel = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.trim().trim_start_matches('-').chars() {
        if c == '-' || c == ' ' {
            upper = true;
        } else if upper {
            camel.extend(c.to_uppercase());
            upper = false;
        } else {
            camel.push(c);
        }
    }
    let names: &[&str] = match camel.as_str() {
        "translateX" | "X" => &["x"],
        "translateY" | "Y" => &["y"],
        "translateZ" | "Z" => &["z"],
        "translate" | "Position" | "position" => &["x", "y"],
        "rotate" | "rotateZ" | "rotationZ" | "Rotation" => &["rotation"],
        "rotateX" => &["rotationX"],
        "rotateY" => &["rotationY"],
        "scale" | "Scale" => &["scaleX", "scaleY"],
        "autoAlpha" => &["opacity", "visible"],
        "alpha" | "Opacity" => &["opacity"],
        "visibility" => &["visible"],
        "background" => &["backgroundColor"],
        "webkitClipPath" | "WebkitClipPath" => &["clipPath"],
        "webkitFilter" | "WebkitFilter" => &["filter"],
        _ => return vec![camel],
    };
    names.iter().map(|s| (*s).to_string()).collect()
}

enum Tok {
    Num(f64, String),
    Color([f64; 4]),
}

/// Splits into `(preceding text, value)` pairs plus trailing text.
fn tokenize(s: &str) -> (Vec<(String, Tok)>, String) {
    const UNITS: [&str; 13] = ["px", "%", "em", "rem", "vw", "vh", "vmin", "vmax", "deg", "rad", "turn", "grad", "ms"];
    let (mut out, mut text, mut rest) = (Vec::new(), String::new(), s);
    while let Some(c) = rest.chars().next() {
        let word = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '#').unwrap_or(rest.len());
        let fresh = !text.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '-');
        if fresh && (c == '#' || c.is_ascii_alphabetic()) && word > 1 {
            let mut end = word;
            if rest.get(end..).is_some_and(|r| r.starts_with('(')) && ["rgb", "rgba", "hsl", "hsla"].contains(&&rest[..end]) {
                end = rest.find(')').map_or(rest.len(), |i| i + 1);
            }
            if let Some(col) = parse_color(&rest[..end]) {
                out.push((std::mem::take(&mut text), Tok::Color(col)));
            } else {
                end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len()).max(1);
                text.push_str(&rest[..end]);
            }
            rest = &rest[end..];
            continue;
        }
        let b = rest.as_bytes();
        let sign = usize::from(matches!(c, '-' | '+'));
        let mut n = sign;
        let mut dot = false;
        while let Some(d) = b.get(n) {
            if *d == b'.' && !dot {
                dot = true;
            } else if !d.is_ascii_digit() {
                break;
            }
            n += 1;
        }
        if let Ok(v) = rest[..n].parse::<f64>() {
            rest = &rest[n..];
            let ulen = rest.find(|c: char| !c.is_ascii_alphabetic() && c != '%').unwrap_or(rest.len());
            let unit = if UNITS.contains(&&rest[..ulen]) { &rest[..ulen] } else { "" };
            rest = &rest[unit.len()..];
            out.push((std::mem::take(&mut text), Tok::Num(v, unit.to_string())));
        } else {
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    (out, text)
}

fn fmt_num(v: f64) -> String {
    let r = (v * 1e5).round() / 1e5;
    if r == 0.0 { "0".into() } else { r.to_string() }
}

fn lerp_color(mut a: [f64; 4], mut b: [f64; 4], p: f64) -> String {
    if a[3] == 0.0 {
        a = [b[0], b[1], b[2], 0.0];
    } else if b[3] == 0.0 {
        b = [a[0], a[1], a[2], 0.0];
    }
    format_color(std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * p).clamp(0.0, 1.0)))
}

/// `inset(0 10%)` -> `inset(0 10% 0 10%)`.
fn expand_inset(s: &str) -> Option<String> {
    let args = s.trim().strip_prefix("inset(")?.strip_suffix(')')?;
    let (edges, round) = args.split_once("round").unwrap_or((args, "0px"));
    let four = |l: &str| {
        let v: Vec<&str> = l.split_whitespace().collect();
        let a = *v.first()?;
        let b = v.get(1).copied().unwrap_or(a);
        Some(format!("{a} {b} {} {}", v.get(2).unwrap_or(&a), v.get(3).unwrap_or(&b)))
    };
    Some(format!("inset({} round {})", four(edges)?, four(round)?))
}

/// Identity counterpart of a filter / shadow list, used to interpolate from `none`.
fn neutral(s: &str) -> String {
    let (toks, tail) = tokenize(s);
    let mut out = String::new();
    for (text, tok) in toks {
        let one = ["brightness(", "contrast(", "saturate(", "opacity("].iter().any(|f| text.ends_with(f));
        out += &text;
        match tok {
            Tok::Num(_, u) => out += &format!("{}{u}", u8::from(one)),
            Tok::Color(c) => out += &format_color([c[0], c[1], c[2], 0.0]),
        }
    }
    out + &tail
}

fn lerp_str(a: &str, b: &str, p: f64) -> Option<String> {
    if let (Some(x), Some(y)) = (parse_color(a), parse_color(b)) {
        return Some(lerp_color(x, y, p));
    }
    let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace() && *c != ',').collect::<String>();
    let ((ta, ea), (tb, eb)) = (tokenize(a), tokenize(b));
    if ta.is_empty() || ta.len() != tb.len() || norm(&ea) != norm(&eb) {
        return None;
    }
    let mut out = String::new();
    for ((sa, x), (sb, y)) in ta.iter().zip(&tb) {
        if norm(sa) != norm(sb) {
            return None;
        }
        out += sb;
        match (x, y) {
            (Tok::Num(x, ux), Tok::Num(y, uy)) if ux == uy || *x == 0.0 || *y == 0.0 || ux.is_empty() || uy.is_empty() => {
                if sb.is_empty() && !out.is_empty() {
                    out.push(' ');
                }
                out += &fmt_num(x + (y - x) * p);
                out += if uy.is_empty() || (*y == 0.0 && !ux.is_empty()) { ux } else { uy };
            }
            (Tok::Color(x), Tok::Color(y)) => out += &lerp_color(*x, *y, p),
            _ => return None,
        }
    }
    Some(out + &eb)
}

/// Interpolates two track values; `None` when they are not interpolable.
pub fn interpolate(a: &Value, b: &Value, p: f64) -> Option<Value> {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        return Some(Value::from(x + (y - x) * p));
    }
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let (mut x, mut y) = (text(a), text(b));
    if x == "none" && y != "none" {
        x = neutral(&y);
    } else if y == "none" && x != "none" {
        y = neutral(&x);
    }
    lerp_str(&x, &y, p).or_else(|| lerp_str(&expand_inset(&x)?, &expand_inset(&y)?, p)).map(Value::from)
}

fn ease_of(k: &HfKeyframeSpec) -> Ease {
    if k.property == "visible" || k.property == "text" {
        return Ease::Hold;
    }
    Ease::parse(&k.easing).unwrap_or(Ease::Linear)
}

/// Evaluates sorted keys at `time` (numbers and colours interpolate; complex strings with matching
/// numeric structure interpolate numerically; anything else holds).
pub fn sample_track(keys: &[HfKeyframeSpec], time: f64) -> Option<Value> {
    let i = keys.partition_point(|k| k.time <= time);
    let Some(a) = i.checked_sub(1).and_then(|j| keys.get(j)) else {
        return keys.first().map(|k| k.value.clone());
    };
    let Some(b) = keys.get(i) else { return Some(a.value.clone()) };
    if a.value == b.value {
        return Some(a.value.clone());
    }
    let p = ease_of(b).eval((time - a.time) / (b.time - a.time).max(1e-12));
    if p == 0.0 {
        return Some(a.value.clone());
    }
    interpolate(&a.value, &b.value, p).or_else(|| Some(a.value.clone()))
}

const JUMP: f64 = 1e-5;

/// Appends one segment, inserting a jump key when its start differs from the previous end.
fn push_segment(keys: &mut Vec<Keyframe>, t0: f64, t1: f64, from: &PropValue, to: &PropValue, seg: &EaseSegment) {
    if keys.last().is_none_or(|k| k.value != *from || (k.time - t0).abs() > 1e-9) {
        push_jump(keys, t0, from);
    }
    let dt = (t1 - t0).max(1e-12);
    let mut end = Keyframe::new(keys.len() as u64 + 1, t1, to.clone());
    if let Some(k) = keys.last_mut() {
        if seg.hold {
            k.out_interp = KeyInterp::Hold;
        } else if !seg.is_linear() {
            let (x1, x2) = (seg.x1.clamp(0.001, 1.0), (1.0 - seg.x2).clamp(0.001, 1.0));
            let (mut a, mut b) = (from.to_components(), to.to_components());
            if a.is_empty() {
                (a, b) = (vec![0.0], vec![1.0]);
            }
            let span = seg.v1 - seg.v0;
            let (r1, r2) = if span.abs() < 1e-12 { (0.0, 0.0) } else { ((seg.y1 - seg.v0) / span, (seg.v1 - seg.y2) / span) };
            let ease = |r: f64, x: f64| a.iter().zip(&b).map(|(a, b)| KeyframeEase::new((b - a) * r / (dt * x), x * 100.0)).collect();
            k.out_ease = ease(r1, x1);
            end.in_ease = ease(r2, x2);
            k.out_interp = KeyInterp::Bezier;
            end.in_interp = KeyInterp::Bezier;
        }
    }
    keys.push(end);
}

/// Makes the value change discontinuously to `v` at `t`.
fn push_jump(keys: &mut Vec<Keyframe>, t: f64, v: &PropValue) {
    let held = keys.len() >= 2 && keys.get(keys.len() - 2).is_some_and(|k| k.out_interp == KeyInterp::Hold);
    if held {
        keys.pop();
    } else if let Some(k) = keys.last_mut() {
        k.time = k.time.min(t - JUMP);
        k.out_interp = KeyInterp::Hold;
    }
    let at = if keys.is_empty() { t } else { (t * 1e6 + 1e-3).floor() / 1e6 };
    keys.push(Keyframe::new(keys.len() as u64 + 1, at, v.clone()));
}

/// Lowers sorted keys onto `prop`, converting eases to exact Bezier handles, splitting a segment into
/// several keys where one cubic cannot represent the ease (elastic, bounce, steps, ...).
/// `map` converts a (possibly intermediate) sampled value into the engine's representation.
pub fn apply_track(prop: &mut Property, keys: &[HfKeyframeSpec], map: &dyn Fn(&Value) -> Option<PropValue>) {
    let steps: Vec<Step> = keys.iter().map(|k| Step { time: k.time, ease: ease_of(k) }).collect();
    let value = |i: usize, p: f64| {
        let a = &keys.get(i)?.value;
        if p == 0.0 {
            return map(a);
        }
        let b = &keys.get(i + 1)?.value;
        if p == 1.0 { map(b) } else { map(&interpolate(a, b, p)?) }
    };
    lower(prop, &steps, &value);
}

struct Step {
    time: f64,
    ease: Ease,
}

/// `value(i, p)` is the engine value at eased progress `p` between keys `i` and `i + 1`.
fn lower(prop: &mut Property, steps: &[Step], value: &dyn Fn(usize, f64) -> Option<PropValue>) {
    let Some(first) = value(0, 0.0) else { return };
    let mut out: Vec<Keyframe> = Vec::new();
    let Some(s0) = steps.first() else { return };
    out.push(Keyframe::new(1, s0.time, first.clone()));
    for (i, w) in steps.windows(2).enumerate() {
        let [k0, k1] = w else { continue };
        let (Some(a), Some(b)) = (value(i, 0.0), value(i, 1.0)) else { continue };
        let dt = k1.time - k0.time;
        if dt <= 2.0 * JUMP {
            if a != b {
                push_jump(&mut out, k1.time, &b);
            }
            continue;
        }
        let discrete = !matches!(a, PropValue::Path(_)) && a.dimension_count() == 0;
        let segs = if a == b {
            vec![EaseSegment::line(0.0, 0.0, 1.0, 1.0)]
        } else if discrete || value(i, 0.5).is_none() {
            Ease::Hold.segments()
        } else {
            k1.ease.segments()
        };
        for g in &segs {
            let at = |p: f64| if p.abs() < 1e-9 { a.clone() } else if (p - 1.0).abs() < 1e-9 { b.clone() } else { value(i, p).unwrap_or_else(|| a.lerp(&b, p)) };
            let t = |u: f64| if u >= 1.0 { k1.time } else { k0.time + dt * u };
            let bent = !g.hold && a != b && {
                let (va, vm, vb) = (at(g.v0).to_components(), at((g.v0 + g.v1) / 2.0).to_components(), at(g.v1).to_components());
                let range = a.to_components().iter().zip(b.to_components()).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max);
                va.iter().zip(&vb).zip(&vm).any(|((x, y), m)| ((x + y) / 2.0 - m).abs() > 0.01 * range + 0.003 * f64::from(u8::from(matches!(a, PropValue::Color(_)))))
            };
            let flat = !g.hold && !g.is_linear() && ((g.v1 - g.v0).abs() < 1e-6 || a.dimension_count() == 0);
            if bent || flat {
                const N: u32 = 16;
                for j in 0..N {
                    let (u0, u1) = (f64::from(j) / f64::from(N), f64::from(j + 1) / f64::from(N));
                    let (u0, u1) = (g.t0 + (g.t1 - g.t0) * u0, g.t0 + (g.t1 - g.t0) * u1);
                    push_segment(&mut out, t(u0), t(u1), &at(g.eval(u0)), &at(g.eval(u1)), &EaseSegment::line(0.0, 0.0, 1.0, 1.0));
                }
            } else {
                push_segment(&mut out, t(g.t0), t(g.t1), &at(g.v0), &at(g.v1), g);
            }
        }
        if out.last().is_some_and(|k| k.value != b) {
            push_jump(&mut out, k1.time, &b);
        }
    }
    prop.value = first;
    if out.iter().all(|k| k.value == prop.value) && out.iter().all(|k| k.out_interp != KeyInterp::Bezier) {
        out.clear();
    }
    for (i, k) in out.iter_mut().enumerate() {
        k.id = i as u64 + 1;
    }
    prop.keyframes = out;
}

/// Combines several scalar tracks into one vector property (e.g. `scaleX` + `scaleY` -> `Scale`).
/// Each entry is `(keys, static value when keys are empty)`. When only one track is animated, or all tracks share key times
/// and eases, exact Bezier keys are produced; otherwise the union is adaptively sampled.
pub fn apply_combined(
    prop: &mut Property,
    tracks: &[(&[HfKeyframeSpec], f64)],
    map: &dyn Fn(&[f64]) -> PropValue,
) {
    let num = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').parse().ok()));
    let animated: Vec<&[HfKeyframeSpec]> = tracks.iter().map(|t| t.0).filter(|k| !k.is_empty()).collect();
    let Some(lead) = animated.first() else {
        prop.value = map(&tracks.iter().map(|t| t.1).collect::<Vec<_>>());
        prop.keyframes.clear();
        return;
    };
    let shared = animated.iter().all(|k| {
        k.len() == lead.len() && k.iter().zip(*lead).enumerate().all(|(i, (a, b))| (a.time - b.time).abs() < 1e-9 && (i == 0 || a.easing == b.easing))
    });
    if shared {
        let steps: Vec<Step> = lead.iter().map(|k| Step { time: k.time, ease: ease_of(k) }).collect();
        lower(prop, &steps, &|i, p| {
            let vals: Vec<f64> = tracks
                .iter()
                .map(|(k, fallback)| {
                    let a = k.get(i).and_then(|k| num(&k.value)).unwrap_or(*fallback);
                    let b = k.get(i + 1).and_then(|k| num(&k.value)).unwrap_or(a);
                    a + (b - a) * p
                })
                .collect();
            Some(map(&vals))
        });
        return;
    }
    let mut times: Vec<f64> = Vec::new();
    for keys in &animated {
        times.extend(keys.iter().map(|k| k.time));
        for w in keys.windows(2) {
            let (t0, dt) = (w[0].time, w[1].time - w[0].time);
            if w[0].value != w[1].value {
                times.extend(ease_of(&w[1]).segments().iter().map(|g| t0 + dt * g.t0));
            }
        }
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 4.0 * JUMP);
    let at = |t: f64| map(&tracks.iter().map(|(k, s)| sample_track(k, t).as_ref().and_then(num).unwrap_or(*s)).collect::<Vec<_>>());
    let range = times.iter().map(|t| at(*t).to_components()).fold(Vec::<(f64, f64)>::new(), |mut r, v| {
        r.resize(v.len(), (f64::INFINITY, f64::NEG_INFINITY));
        r.iter_mut().zip(v).for_each(|(r, v)| *r = (r.0.min(v), r.1.max(v)));
        r
    });
    let mut out: Vec<Keyframe> = Vec::new();
    let line = EaseSegment::line(0.0, 0.0, 1.0, 1.0);
    for w in times.windows(2) {
        let mut stack = vec![(w[0], w[1], 0)];
        while let Some((a, b, depth)) = stack.pop() {
            let end = if b == w[1] { b - JUMP / 10.0 } else { b };
            let (va, vb) = (at(a), at(end));
            let (ca, cb) = (va.to_components(), vb.to_components());
            let ok = [0.25, 0.5, 0.75].iter().all(|u| {
                let c = at(a + (end - a) * u).to_components();
                c.iter().enumerate().all(|(i, v)| {
                    let (x, y) = (ca.get(i).unwrap_or(v), cb.get(i).unwrap_or(v));
                    (x + (y - x) * u - v).abs() <= range.get(i).map_or(0.0, |r| (r.1 - r.0) * 0.002) + 1e-9
                })
            });
            if ok || depth >= 7 {
                let close = |k: &Keyframe| k.value.to_components().iter().zip(&ca).enumerate().all(|(i, (x, y))| (x - y).abs() <= range.get(i).map_or(0.0, |r| (r.1 - r.0) * 0.002) + 1e-9);
                let from = out.last().filter(|k| close(k)).map_or(va, |k| k.value.clone());
                push_segment(&mut out, a, b, &from, &vb, &line);
            } else {
                let m = (a + b) / 2.0;
                stack.push((m, b, depth + 1));
                stack.push((a, m, depth + 1));
            }
        }
    }
    if let Some(t) = times.last() {
        let v = at(*t);
        let far = out.last().is_none_or(|k| k.value.to_components().iter().zip(v.to_components()).any(|(a, b)| (a - b).abs() > 1e-2));
        if far {
            push_jump(&mut out, *t, &v);
        } else if let Some(k) = out.last_mut() {
            k.value = v;
        }
    }
    for (i, k) in out.iter_mut().enumerate() {
        k.id = i as u64 + 1;
    }
    prop.value = out.first().map_or_else(|| prop.value.clone(), |k| k.value.clone());
    prop.keyframes = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t: f64, v: impl Into<Value>, e: &str) -> HfKeyframeSpec {
        HfKeyframeSpec { property: "x".into(), time: t, value: v.into(), easing: e.into() }
    }

    #[test]
    fn samples_strings_and_colours() {
        let k = [key(0.0, "inset(0 100% 0 0)", ""), key(1.0, "inset(0%)", "none")];
        assert_eq!(interpolate(&"inset(0 100% 0 0)".into(), &"inset(0 0% 0 0)".into(), 0.5), Some("inset(0 50% 0 0)".into()));
        assert!(sample_track(&k, 0.5).unwrap().as_str().unwrap().starts_with("inset(0% 50%"));
        assert_eq!(interpolate(&"none".into(), &"blur(10px)".into(), 0.5), Some("blur(5px)".into()));
        assert_eq!(interpolate(&"M0 0 L10-5".into(), &"M0 0 L20-15".into(), 0.5), Some("M0 0 L15 -10".into()));
        assert_eq!(interpolate(&"#000000".into(), &"#ffffff".into(), 1.0), Some("#ffffff".into()));
    }

    #[test]
    fn vector_lowering_matches_eases() {
        for (e, tol) in [("power4.inOut", 0.005), ("sine.out", 0.005), ("expo.out", 0.005), ("circ.out", 0.005), ("back.out(2)", 0.005), ("ease", 0.005), ("elastic.out(1,0.3)", 0.01), ("bounce.out", 0.01), ("spring(0.6)", 0.01), ("steps(4, end)", 1e-9), ("steps(4, start)", 1e-9), ("hold", 1e-9), ("none", 1e-9)] {
            let mut p = Property::new(1, "p", "p", PropValue::Vec2([0.0; 2]));
            let (x, y) = ([key(1.0, 0.0, ""), key(3.0, 100.0, e)], [key(1.0, 50.0, ""), key(3.0, -150.0, e)]);
            apply_combined(&mut p, &[(&x, 0.0), (&y, 0.0)], &|v| PropValue::Vec2([v[0], v[1]]));
            let ease = Ease::parse(e).unwrap();
            for i in 1..=400 {
                let t = 1.0 + f64::from(i) / 200.0;
                let v = p.eval_at(t).as_vec2().unwrap();
                let want = ease.eval((t - 1.0) / 2.0);
                assert!((v[0] / 100.0 - want).abs() <= tol, "{e} at {t}: {} vs {want}", v[0] / 100.0);
                assert!((50.0 - v[1] - 2.0 * v[0]).abs() < 1e-6, "{e} leaves the line");
            }
        }
    }

    #[test]
    fn unaligned_tracks_are_sampled() {
        let (x, y) = ([key(0.0, 0.0, ""), key(2.0, 100.0, "power2.out")], [key(1.0, 0.0, ""), key(3.0, 10.0, "hold")]);
        let mut p = Property::new(1, "p", "p", PropValue::Vec2([0.0; 2]));
        apply_combined(&mut p, &[(&x, 0.0), (&y, 0.0)], &|v| PropValue::Vec2([v[0], v[1]]));
        assert!((p.eval_at(1.0).as_vec2().unwrap()[0] - 87.5).abs() < 0.5);
        assert_eq!(p.eval_at(2.9).as_vec2().unwrap()[1], 0.0);
        assert_eq!(p.eval_at(3.0).as_vec2().unwrap(), [100.0, 10.0]);
    }
}
