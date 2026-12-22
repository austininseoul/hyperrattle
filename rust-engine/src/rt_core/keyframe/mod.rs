// AUTO-GENERATED from crates/keyframe (.rt) by tools/rattle_to_rust.py
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_patterns, clippy::all)]


/// Exact fixed-point temporal keyframe interpolation, cubic Bezier ease solving,
/// speed/velocity evaluation, and roving-keyframe timing for RattleFX (L0).

use crate::rt_core::geom::{FP_SCALE, clamp_i64, clamp_u32, lerp_i64};
use crate::rt_core::time::TICKS_PER_SEC_I64;

pub const MIN_INFLUENCE_FP: u32 = 10;      // 0.1%
pub const MAX_INFLUENCE_FP: u32 = 10_000;  // 100.0%
pub const EASY_EASE_INFLUENCE_FP: u32 = 3_333; // 33.33%

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterpType {
    Linear,
    Bezier,
    Hold,
    AutoBezier,
    ContinuousBezier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EaseHandle {
    /// Rate of change in `value_fp` units per second (`TICKS_PER_SEC_I64` ticks).
    pub speed_fp: i64,
    /// Temporal influence in fixed-point basis points (`10..=10_000`, i.e. 0.1%..=100%).
    pub influence_fp: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyframe1D {
    pub ticks: i64,
    pub value_fp: i64,
    pub in_interp: InterpType,
    pub out_interp: InterpType,
    pub in_ease: EaseHandle,
    pub out_ease: EaseHandle,
    pub roving: bool,
}

impl EaseHandle {
    pub fn new(speed_fp: i64, influence_fp: u32) -> EaseHandle {
        EaseHandle {
            speed_fp,
            influence_fp: clamp_u32(influence_fp, MIN_INFLUENCE_FP, MAX_INFLUENCE_FP),
        }
    }
}

impl Keyframe1D {
    pub fn linear(ticks: i64, value_fp: i64) -> Keyframe1D {
        let ease = EaseHandle {
            speed_fp: 0,
            influence_fp: EASY_EASE_INFLUENCE_FP,
        };
        Keyframe1D {
            ticks,
            value_fp,
            in_interp: InterpType::Linear,
            out_interp: InterpType::Linear,
            in_ease: ease,
            out_ease: ease,
            roving: false,
        }
    }

    pub fn hold(ticks: i64, value_fp: i64) -> Keyframe1D {
        let ease = EaseHandle {
            speed_fp: 0,
            influence_fp: EASY_EASE_INFLUENCE_FP,
        };
        Keyframe1D {
            ticks,
            value_fp,
            in_interp: InterpType::Linear,
            out_interp: InterpType::Hold,
            in_ease: ease,
            out_ease: ease,
            roving: false,
        }
    }

    pub fn easy_ease(ticks: i64, value_fp: i64) -> Keyframe1D {
        let ease = easy_ease_handle();
        Keyframe1D {
            ticks,
            value_fp,
            in_interp: InterpType::Bezier,
            out_interp: InterpType::Bezier,
            in_ease: ease,
            out_ease: ease,
            roving: false,
        }
    }
}

/// Standard After Effects Easy Ease handle (`speed = 0`, `influence = 33.33%`).
pub fn easy_ease_handle() -> EaseHandle {
    EaseHandle {
        speed_fp: 0,
        influence_fp: EASY_EASE_INFLUENCE_FP,
    }
}

fn is_hold(interp: InterpType) -> bool {
    match interp {
        InterpType::Hold => true,
        _ => false,
    }
}

fn is_linear(interp: InterpType) -> bool {
    match interp {
        InterpType::Linear => true,
        _ => false,
    }
}

/// Overflow-safe signed `(a * mul) / div` with round-to-nearest.
fn mul_div_i64(a: i64, mul: i64, div: i64) -> i64 {
    if div == 0 {
        return 0;
    }
    let neg = (a < 0) ^ (mul < 0) ^ (div < 0);
    let ua: u64 = if a < 0 { (0u64).wrapping_sub(a as u64) } else { a as u64 };
    let um: u64 = if mul < 0 { (0u64).wrapping_sub(mul as u64) } else { mul as u64 };
    let ud: u64 = if div < 0 { (0u64).wrapping_sub(div as u64) } else { div as u64 };

    let q_base = ua / ud;
    let r_base = ua % ud;
    let rem_prod = r_base.saturating_mul(um);
    let total = q_base
        .saturating_mul(um)
        .saturating_add((rem_prod.saturating_add(ud / 2)) / ud);

    if neg {
        (0i64).wrapping_sub(total as i64)
    } else {
        total as i64
    }
}

/// Evaluates a 1D cubic Bezier curve `B(t)` at `t_fp` in `0..=FP_SCALE` (`0..=10_000`)
/// using De Casteljau subdivision. Safe across the full `i64` range.
pub fn eval_cubic_bezier_1d_fp(t_fp: i64, p0: i64, p1: i64, p2: i64, p3: i64) -> i64 {
    let t = clamp_i64(t_fp, 0, FP_SCALE);
    if t == 0 {
        return p0;
    }
    if t == FP_SCALE {
        return p3;
    }
    let q0 = lerp_i64(p0, p1, t);
    let q1 = lerp_i64(p1, p2, t);
    let q2 = lerp_i64(p2, p3, t);
    let r0 = lerp_i64(q0, q1, t);
    let r1 = lerp_i64(q1, q2, t);
    lerp_i64(r0, r1, t)
}

/// Exact normalized Bernstein X evaluation for `x(t)` with endpoints `0` and `FP_SCALE` (`10_000`),
/// and interior control points `x1, x2` in `0..=10_000`.
fn eval_unit_bezier_x(t: u64, x1: u64, x2: u64) -> u64 {
    let s: u64 = FP_SCALE as u64;
    let u: u64 = s - t;
    // Max sum <= 1.5e16 < u64::MAX (~1.84e19), zero overflow and zero rounding drift.
    let term1 = 3u64 * u * u * t * x1;
    let term2 = 3u64 * u * t * t * x2;
    let term3 = t * t * t * s;
    let den: u64 = s * s * s;
    (term1 + term2 + term3 + den / 2) / den
}

/// Solves monotonic normalized cubic Bezier `X(t) = x_fp` for `t_fp` in `0..=FP_SCALE`
/// via binary search. Control points `x1_fp` and `x2_fp` are clamped into `0..=FP_SCALE`.
pub fn solve_bezier_x_for_t(x_fp: i64, x1_fp: i64, x2_fp: i64) -> i64
{
    if x_fp <= 0 {
        return 0;
    }
    if x_fp >= FP_SCALE {
        return FP_SCALE;
    }
    let target = x_fp as u64;
    let x1 = clamp_i64(x1_fp, 0, FP_SCALE) as u64;
    let x2 = clamp_i64(x2_fp, 0, FP_SCALE) as u64;

    let mut lo: u64 = 0;
    let mut hi: u64 = FP_SCALE as u64;
    let mut iter: u32 = 0;
    while iter < 16 && lo < hi {
        let mid = (lo + hi) / 2;
        let xm = eval_unit_bezier_x(mid, x1, x2);
        if xm < target {
            lo = mid + 1;
        } else {
            hi = mid;
        }
        iter += 1;
    }
    if lo > 0 {
        let x_hi = eval_unit_bezier_x(lo, x1, x2);
        let x_lo = eval_unit_bezier_x(lo - 1, x1, x2);
        let d_hi = if x_hi >= target { x_hi - target } else { target - x_hi };
        let d_lo = if target >= x_lo { target - x_lo } else { x_lo - target };
        if d_lo < d_hi {
            return (lo - 1) as i64;
        }
    }
    lo as i64
}

/// Evaluates normalized unit-square cubic Bezier `(0,0) -> (p1x,p1y) -> (p2x,p2y) -> (10000,10000)`
/// at normalized X progress `x_fp` in `0..=FP_SCALE`.
pub fn eval_cubic_bezier_fp(x_fp: i64, p1x: i64, p1y: i64, p2x: i64, p2y: i64) -> i64 {
    let t = solve_bezier_x_for_t(x_fp, p1x, p2x);
    eval_cubic_bezier_1d_fp(t, 0, p1y, p2y, FP_SCALE)
}

/// Evaluates the segment between adjacent keyframes `k0` and `k1` at `ticks`.
pub fn eval_segment_1d(k0: Keyframe1D, k1: Keyframe1D, ticks: i64) -> i64 {
    if ticks <= k0.ticks || k1.ticks <= k0.ticks {
        return k0.value_fp;
    }
    if ticks >= k1.ticks {
        return k1.value_fp;
    }
    if is_hold(k0.out_interp) {
        return k0.value_fp;
    }

    let dt = k1.ticks - k0.ticks;
    let elapsed = ticks - k0.ticks;
    let dv = k1.value_fp - k0.value_fp;

    if is_linear(k0.out_interp) && is_linear(k1.in_interp) {
        return k0.value_fp + mul_div_i64(dv, elapsed, dt);
    }

    let x_fp = clamp_i64(mul_div_i64(elapsed, FP_SCALE, dt), 0, FP_SCALE);

    let inf0 = if is_linear(k0.out_interp) {
        EASY_EASE_INFLUENCE_FP as i64
    } else {
        clamp_u32(k0.out_ease.influence_fp, MIN_INFLUENCE_FP, MAX_INFLUENCE_FP) as i64
    };
    let inf1 = if is_linear(k1.in_interp) {
        EASY_EASE_INFLUENCE_FP as i64
    } else {
        clamp_u32(k1.in_ease.influence_fp, MIN_INFLUENCE_FP, MAX_INFLUENCE_FP) as i64
    };

    let x1 = inf0;
    let x2 = FP_SCALE - inf1;

    let linear_speed = mul_div_i64(dv, TICKS_PER_SEC_I64, dt);
    let s0 = if is_linear(k0.out_interp) { linear_speed } else { k0.out_ease.speed_fp };
    let s1 = if is_linear(k1.in_interp) { linear_speed } else { k1.in_ease.speed_fp };

    // Handle Y displacement: speed * (dt / TICKS_PER_SEC) * (influence / FP_SCALE)
    let dy0 = mul_div_i64(mul_div_i64(s0, dt, TICKS_PER_SEC_I64), inf0, FP_SCALE);
    let dy1 = mul_div_i64(mul_div_i64(s1, dt, TICKS_PER_SEC_I64), inf1, FP_SCALE);

    let p0 = k0.value_fp;
    let p1 = p0 + dy0;
    let p3 = k1.value_fp;
    let p2 = p3 - dy1;

    let t_fp = solve_bezier_x_for_t(x_fp, x1, x2);
    eval_cubic_bezier_1d_fp(t_fp, p0, p1, p2, p3)
}

/// Binary searches sorted keyframes `keys` for the segment containing `ticks`.
fn find_segment_index(keys: &[Keyframe1D], ticks: i64) -> usize {
    let mut lo: usize = 0;
    let mut hi: usize = keys.len() - 2;
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if keys[mid].ticks <= ticks {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// Evaluates a sorted 1D keyframe track at `ticks`.
pub fn eval_track_1d(keys: &[Keyframe1D], ticks: i64) -> i64 {
    let n = keys.len();
    if n == 0 {
        return 0;
    }
    if n == 1 || ticks <= keys[0].ticks {
        return keys[0].value_fp;
    }
    if ticks >= keys[n - 1].ticks {
        return keys[n - 1].value_fp;
    }
    let idx = find_segment_index(keys, ticks);
    eval_segment_1d(keys[idx], keys[idx + 1], ticks)
}

/// Evaluates instantaneous speed (in `value_fp` units per second) along a sorted 1D track at `ticks`.
pub fn eval_speed_1d(keys: &[Keyframe1D], ticks: i64) -> i64 {
    let n = keys.len();
    if n < 2 || ticks < keys[0].ticks || ticks > keys[n - 1].ticks {
        return 0;
    }
    let idx = if ticks >= keys[n - 1].ticks {
        n - 2
    } else {
        find_segment_index(keys, ticks)
    };
    let k0 = keys[idx];
    let k1 = keys[idx + 1];
    if k1.ticks <= k0.ticks || is_hold(k0.out_interp) {
        return 0;
    }
    if is_linear(k0.out_interp) && is_linear(k1.in_interp) {
        return mul_div_i64(k1.value_fp - k0.value_fp, TICKS_PER_SEC_I64, k1.ticks - k0.ticks);
    }
    // Central finite difference (+/- 300 ticks = 0.5 ms) clamped strictly inside the active segment.
    let eps: i64 = 300;
    let t_lo = if ticks - eps < k0.ticks { k0.ticks } else { ticks - eps };
    let t_hi = if ticks + eps > k1.ticks { k1.ticks } else { ticks + eps };
    if t_hi <= t_lo {
        return 0;
    }
    let v_lo = eval_segment_1d(k0, k1, t_lo);
    let v_hi = eval_segment_1d(k0, k1, t_hi);
    mul_div_i64(v_hi - v_lo, TICKS_PER_SEC_I64, t_hi - t_lo)
}

/// Computes the interpolated timestamp for a roving keyframe positioned along a spatial path
/// between `prev_t` and `next_t` at cumulative arc length `dist_prev` out of `dist_total`.
pub fn compute_roving_time(prev_t: i64, next_t: i64, dist_prev: i64, dist_total: i64) -> i64 {
    if dist_total <= 0 || next_t <= prev_t {
        return prev_t;
    }
    let d = clamp_i64(dist_prev, 0, dist_total);
    prev_t + mul_div_i64(next_t - prev_t, d, dist_total)
}
