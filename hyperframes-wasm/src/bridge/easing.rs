//! Dialect keyframes -> engine keyframes with speed/influence handles.

use hyperframes_bridge::api::HfKeyframeSpec;
use rattlefx_engine::model::{KeyInterp, Keyframe, KeyframeEase, PropValue, Property};
use serde_json::Value;

/// The engine clamps handle influence to this fraction of the segment.
const MIN_X: f64 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Easing {
    Linear,
    Hold,
    /// CSS control points `x1 y1 x2 y2`.
    Bezier([f64; 4]),
}

impl Easing {
    /// Unknown or malformed names are linear.
    pub fn parse(s: &str) -> Self {
        let key: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '_').collect::<String>().to_ascii_lowercase();
        match key.as_str() {
            "hold" | "stepend" | "steps(1)" | "steps(1,end)" => return Self::Hold,
            // Easy Ease, not the CSS keyword.
            "ease" | "easyease" => return Self::Bezier([1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0]),
            "easein" => return Self::Bezier([0.42, 0.0, 1.0, 1.0]),
            "easeout" => return Self::Bezier([0.0, 0.0, 0.58, 1.0]),
            "easeinout" => return Self::Bezier([0.42, 0.0, 0.58, 1.0]),
            _ => {}
        }
        let lower = s.trim().to_ascii_lowercase();
        let Some(args) = lower.strip_prefix("cubic-bezier(").and_then(|r| r.strip_suffix(')')) else {
            return Self::Linear;
        };
        let nums: Option<Vec<f64>> =
            args.split(',').map(|v| v.trim().parse().ok().filter(|v: &f64| v.is_finite())).collect();
        match nums.as_deref() {
            Some(&[x1, y1, x2, y2]) => Self::Bezier([x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2]),
            _ => Self::Linear,
        }
    }
}

pub(super) fn json_number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|v| v.is_finite())
}

/// Replaces `property`'s keyframes with `keys` (scalar, any order). `map` converts dialect values
/// to engine units. Non-numeric values are skipped.
pub(super) fn animate_scalar(property: &mut Property, keys: &[&HfKeyframeSpec], map: &dyn Fn(f64) -> f64) {
    animate_value(property, keys, &|v| json_number(v).map(|v| PropValue::Scalar(map(v))));
}

/// [`animate_scalar`] for any value type; vectors get one handle per dimension.
pub(super) fn animate_value(
    property: &mut Property,
    keys: &[&HfKeyframeSpec],
    map: &dyn Fn(&Value) -> Option<PropValue>,
) {
    let mut keyed: Vec<(f64, PropValue, Easing)> = keys
        .iter()
        .filter(|k| k.time.is_finite())
        .filter_map(|k| Some((k.time, map(&k.value)?, Easing::parse(&k.easing))))
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The later of two keys at one time wins.
    keyed.dedup_by(|next, kept| {
        let same = (next.0 - kept.0).abs() < 1e-6;
        if same {
            std::mem::swap(next, kept);
        }
        same
    });
    let easings: Vec<Easing> = keyed.iter().map(|k| k.2).collect();
    property.keyframes =
        keyed.into_iter().zip(1..).map(|((time, value, _), id)| Keyframe::new(id, time, value)).collect();
    if let Some(first) = property.keyframes.first() {
        property.value = first.value.clone();
    }
    for (pair, easing) in (0..property.keyframes.len().saturating_sub(1)).zip(easings) {
        if let Some([k0, k1]) = property.keyframes.get_mut(pair..pair + 2) {
            shape_segment(k0, k1, easing);
        }
    }
}

fn shape_segment(k0: &mut Keyframe, k1: &mut Keyframe, easing: Easing) {
    k1.in_interp = KeyInterp::Linear;
    // Paths ease a unit progress value; other dimensionless values can only switch.
    let deltas: Vec<f64> = match (&k0.value, &k1.value) {
        (PropValue::Path(_), PropValue::Path(_)) => vec![1.0],
        (a, b) => b.to_components().iter().zip(a.to_components()).map(|(b, a)| b - a).collect(),
    };
    let dt = k1.time - k0.time;
    match easing {
        Easing::Hold => k0.out_interp = KeyInterp::Hold,
        _ if deltas.is_empty() || dt <= 0.0 => k0.out_interp = KeyInterp::Hold,
        Easing::Linear => k0.out_interp = KeyInterp::Linear,
        Easing::Bezier([x1, y1, x2, y2]) => {
            let handle = |x: f64, y: f64| {
                let x = x.max(MIN_X);
                deltas.iter().map(|d| KeyframeEase::new(y / x * d / dt, x * 100.0)).collect()
            };
            k0.out_interp = KeyInterp::Bezier;
            k0.out_ease = handle(x1, y1);
            k1.in_interp = KeyInterp::Bezier;
            k1.in_ease = handle(1.0 - x2, 1.0 - y2);
        }
    }
}

/// Merges scalar axes into the `Vec3` property `target`. Axes that share key times and holds are
/// carried over exactly; otherwise the result is subdivided until it is within `tolerance`.
pub(super) fn merge_axes(target: &mut Property, axes: [&Property; 3], tolerance: f64) {
    if !merge_aligned(target, axes) {
        merge_sampled(target, axes, tolerance);
    }
}

fn eval_axes(axes: [&Property; 3], t: f64) -> [f64; 3] {
    axes.map(|p| p.eval_at(t).as_f64().unwrap_or(0.0))
}

/// `false` when the animated axes differ in key times or holds, which one vector key cannot express.
pub(super) fn merge_aligned(target: &mut Property, axes: [&Property; 3]) -> bool {
    let animated: Vec<&Property> = axes.into_iter().filter(|p| p.is_animated()).collect();
    let Some(first) = animated.first() else {
        target.keyframes.clear();
        target.value = PropValue::Vec3(eval_axes(axes, 0.0));
        return true;
    };
    let aligned = animated.iter().all(|p| {
        p.keyframes.len() == first.keyframes.len()
            && p.keyframes.iter().zip(&first.keyframes).enumerate().all(|(i, (a, b))| {
                (a.time - b.time).abs() < 1e-6
                    && (i + 1 == p.keyframes.len()
                        || (a.out_interp == KeyInterp::Hold) == (b.out_interp == KeyInterp::Hold))
            })
    });
    if !aligned {
        return false;
    }
    let count = first.keyframes.len();
    let value = |p: &Property, i: usize| {
        p.keyframes.get(i).map_or(&p.value, |k| &k.value).as_f64().unwrap_or(0.0)
    };
    let mut keys = Vec::with_capacity(count);
    for (i, src) in first.keyframes.iter().enumerate() {
        let mut key = Keyframe::new(src.id, src.time, PropValue::Vec3(axes.map(|p| value(p, i))));
        let sides = |i: usize, out: bool| {
            let interp = |k: &Keyframe| if out { k.out_interp } else { k.in_interp };
            let modes: Vec<KeyInterp> = animated.iter().map(|p| interp(&p.keyframes[i])).collect();
            let mode = [KeyInterp::Hold, KeyInterp::Bezier]
                .into_iter()
                .find(|m| modes.contains(m))
                .unwrap_or(KeyInterp::Linear);
            let (a, b) = if out { (i, (i + 1).min(count - 1)) } else { (i.saturating_sub(1), i) };
            let dt = first.keyframes[b].time - first.keyframes[a].time;
            let ease = axes.map(|p| {
                let bezier = p.keyframes.get(i).filter(|k| interp(k) == KeyInterp::Bezier);
                let stored = bezier.and_then(|k| if out { k.out_ease.first() } else { k.in_ease.first() });
                stored.copied().unwrap_or_else(|| {
                    let speed = if dt > 0.0 { (value(p, b) - value(p, a)) / dt } else { 0.0 };
                    KeyframeEase::new(speed, KeyframeEase::EASY_EASE_INFLUENCE)
                })
            });
            (mode, ease.to_vec())
        };
        (key.out_interp, key.out_ease) = sides(i, true);
        (key.in_interp, key.in_ease) = sides(i, false);
        keys.push(key);
    }
    target.value = keys[0].value.clone();
    target.keyframes = keys;
    true
}

fn merge_sampled(target: &mut Property, axes: [&Property; 3], tolerance: f64) {
    let mut times: Vec<f64> = axes.iter().flat_map(|p| p.keyframes.iter().map(|k| k.time)).collect();
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut samples: Vec<(f64, [f64; 3])> = times.first().map(|&t| (t, eval_axes(axes, t))).into_iter().collect();
    for pair in times.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        // A held axis jumps at `b`: approach it with the value from just before.
        let jumps = axes.iter().any(|p| {
            p.keyframes.windows(2).any(|k| k[0].out_interp == KeyInterp::Hold && (k[1].time - b).abs() < 1e-6)
        });
        let end = if jumps { b - 1e-4_f64.min((b - a) * 0.5) } else { b };
        subdivide(axes, a, end, tolerance, 12, &mut samples);
        if jumps {
            samples.push((b, eval_axes(axes, b)));
        }
    }
    target.keyframes =
        samples.into_iter().zip(1..).map(|((t, v), id)| Keyframe::new(id, t, PropValue::Vec3(v))).collect();
    if let Some(first) = target.keyframes.first() {
        target.value = first.value.clone();
    }
}

fn subdivide(axes: [&Property; 3], a: f64, b: f64, tolerance: f64, depth: u32, out: &mut Vec<(f64, [f64; 3])>) {
    let (va, vb) = (eval_axes(axes, a), eval_axes(axes, b));
    let bent = (1..8).any(|i| {
        let u = f64::from(i) / 8.0;
        let v = eval_axes(axes, a + (b - a) * u);
        (0..3).any(|d| (va[d] + (vb[d] - va[d]) * u - v[d]).abs() > tolerance)
    });
    if bent && depth > 0 {
        let mid = (a + b) * 0.5;
        subdivide(axes, a, mid, tolerance, depth - 1, out);
        subdivide(axes, mid, b, tolerance, depth - 1, out);
    } else {
        out.push((b, vb));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(time: f64, value: f64, easing: &str) -> HfKeyframeSpec {
        HfKeyframeSpec { property: "x".into(), time, value: json!(value), easing: easing.into() }
    }

    fn scalar(keys: &[HfKeyframeSpec]) -> Property {
        let mut p = Property::new(1, "p", "p", PropValue::Scalar(0.0));
        animate_scalar(&mut p, &keys.iter().collect::<Vec<_>>(), &|v| v);
        p
    }

    /// Independent CSS solver: plain bisection.
    fn css([x1, y1, x2, y2]: [f64; 4], x: f64) -> f64 {
        let b = |t: f64, p: f64, q: f64| 3.0 * (1.0 - t).powi(2) * t * p + 3.0 * (1.0 - t) * t * t * q + t.powi(3);
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..80 {
            let mid = (lo + hi) / 2.0;
            if b(mid, x1, x2) < x { lo = mid } else { hi = mid }
        }
        b(lo, y1, y2)
    }

    #[test]
    fn multi_segment_curves_match_css() {
        let third = 1.0 / 3.0;
        let curves: [(&str, [f64; 4]); 6] = [
            ("ease", [third, 0.0, 2.0 * third, 1.0]),
            ("linear", [third, third, 2.0 * third, 2.0 * third]),
            ("cubic-bezier(.16,1,.3,1)", [0.16, 1.0, 0.3, 1.0]),
            ("cubic-bezier(0.34, 1.56, 0.64, 1)", [0.34, 1.56, 0.64, 1.0]),
            ("cubic-bezier(0,0.8,1,0.2)", [0.0, 0.8, 1.0, 0.2]),
            ("easeIn", [0.42, 0.0, 1.0, 1.0]),
        ];
        // Every curve next to every other, so shared keys carry different handles.
        for (a, ca) in curves {
            for (b, cb) in curves {
                let p = scalar(&[key(3.5, 40.0, ""), key(0.5, 10.0, a), key(1.5, 210.0, b)]);
                for i in 0..=20 {
                    let u = f64::from(i) / 20.0;
                    let first = p.eval_at(0.5 + u).as_f64().unwrap();
                    assert!((first - (10.0 + 200.0 * css(ca, u))).abs() < 2.0, "{a} then {b} at {u}: {first}");
                    let second = p.eval_at(1.5 + 2.0 * u).as_f64().unwrap();
                    assert!((second - (210.0 - 170.0 * css(cb, u))).abs() < 1.7, "{b} after {a} at {u}: {second}");
                }
            }
        }
    }

    #[test]
    fn hold_then_ease() {
        let p = scalar(&[key(0.0, 5.0, "hold"), key(1.0, 9.0, "ease"), key(2.0, 19.0, "")]);
        assert_eq!(p.eval_at(0.99).as_f64(), Some(5.0));
        assert!((p.eval_at(1.5).as_f64().unwrap() - 14.0).abs() < 1e-6);
    }

    #[test]
    fn merged_axes_follow_the_separate_curves() {
        let x = scalar(&[key(0.0, 0.0, "cubic-bezier(.16,1,.3,1)"), key(2.0, 1000.0, "")]);
        let aligned = scalar(&[key(0.0, 50.0, "linear"), key(2.0, -50.0, "")]);
        let other = scalar(&[key(0.5, 0.0, "hold"), key(1.0, 300.0, "ease"), key(3.0, 0.0, "")]);
        let z = Property::new(3, "z", "z", PropValue::Scalar(7.0));
        for (y, exact) in [(&aligned, true), (&other, false)] {
            let mut p = Property::new(2, "Position", "", PropValue::Vec3([0.0; 3]));
            merge_axes(&mut p, [&x, y, &z], 0.25);
            assert_eq!(p.keyframes.len() == 2, exact);
            for i in 0..=300 {
                let t = f64::from(i) / 100.0;
                let (got, want) = (p.eval_at(t).as_vec3().unwrap(), eval_axes([&x, y, &z], t));
                assert!((0..3).all(|d| (got[d] - want[d]).abs() < 0.5), "{t}: {got:?} {want:?}");
            }
        }
    }
}
