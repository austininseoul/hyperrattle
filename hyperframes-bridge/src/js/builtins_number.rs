//! Number and Math.
use super::*;
use crate::js::value::{num_to_string, str_to_num};

fn this_num(it: &mut Interp, this: &Value) -> R<f64> {
    let v = own(this, "@@prim").unwrap_or_else(|| this.clone());
    it.to_number(&v)
}

/// Fixed notation; exact binary ties round away from zero as ECMAScript requires.
pub(super) fn fixed(n: f64, digits: usize) -> String {
    if !n.is_finite() || n.abs() >= 1e21 {
        return num_to_string(n);
    }
    let scaled = n.abs() * 2f64.powi(digits as i32 + 1);
    let longer = format!("{:.*}", digits + 1, n);
    let tie = scaled.fract() == 0.0 && longer.ends_with('5');
    let n = if tie { n + n.signum() * 10f64.powi(-(digits as i32) - 2) } else { n };
    let s = format!("{n:.digits$}");
    if n == 0.0 { s.trim_start_matches('-').to_string() } else { s }
}

pub(super) fn group(s: &str) -> String {
    let (sign, s) = s.strip_prefix('-').map_or(("", s), |r| ("-", r));
    let (int, frac) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    let mut out = sign.to_string();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

fn radix(n: f64, base: u32) -> String {
    let (mut int, mut frac) = (n.abs().trunc(), n.abs().fract());
    let digit = |d: f64| char::from_digit(d as u32, base).unwrap_or('0');
    let b = f64::from(base);
    let mut head = Vec::new();
    while int >= 1.0 && head.len() < 1100 {
        head.push(digit(int % b));
        int = (int / b).trunc();
    }
    if head.is_empty() {
        head.push('0');
    }
    let mut out = String::from(if n < 0.0 { "-" } else { "" });
    out.extend(head.iter().rev());
    if frac > 0.0 {
        out.push('.');
        let limit = (53.0 / b.log2()).ceil() as usize;
        for _ in 0..limit {
            frac *= b;
            out.push(digit(frac.trunc()));
            frac = frac.fract();
            if frac == 0.0 {
                break;
            }
        }
    }
    out
}

fn parse_float(it: &mut Interp, a: &[Value]) -> R {
    let s = it.to_str(&arg(a, 0))?;
    let s = s.trim_start();
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if body.starts_with("Infinity") {
        return Ok(Value::Num(if s.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY }));
    }
    let end = s.find(|c: char| !c.is_ascii_digit() && !"+-.eE".contains(c)).unwrap_or(s.len()).min(400);
    let best = (1..=end).rev().filter_map(|i| s.get(..i)?.parse::<f64>().ok()).next();
    Ok(Value::Num(best.unwrap_or(f64::NAN)))
}

fn parse_int(it: &mut Interp, a: &[Value]) -> R {
    let s = it.to_str(&arg(a, 0))?;
    let mut base = int_arg(it, a, 1, 0.0)?;
    let s = s.trim_start();
    let (neg, mut s) = (s.starts_with('-'), s.strip_prefix(['+', '-']).unwrap_or(s));
    if (base == 0.0 || base == 16.0) && let Some(r) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (s, base) = (r, 16.0);
    }
    let base = if base == 0.0 { 10.0 } else { base };
    if !(2.0..=36.0).contains(&base) {
        return Ok(Value::Num(f64::NAN));
    }
    let digits: Vec<u32> = s.chars().map_while(|c| c.to_digit(base as u32)).collect();
    if digits.is_empty() {
        return Ok(Value::Num(f64::NAN));
    }
    let n = digits.iter().fold(0.0, |n, d| n * base + f64::from(*d));
    Ok(Value::Num(if neg { -n } else { n }))
}

pub(super) fn install(it: &mut Interp) {
    let ctor = |it: &mut Interp, this: &Value, a: &[Value]| {
        let v = Value::Num(if a.is_empty() { 0.0 } else { it.to_number(&arg(a, 0))? });
        if fresh(this) {
            put(this, "@@prim", v.clone());
        }
        Ok(v)
    };
    let protos: &[(&str, Method)] = &[
        ("toFixed", |it, this, a| {
            let d = int_arg(it, a, 0, 0.0)?.clamp(0.0, 100.0) as usize;
            Ok(string(fixed(this_num(it, this)?, d)))
        }),
        ("toString", |it, this, a| {
            let (n, b) = (this_num(it, this)?, int_arg(it, a, 0, 10.0)?);
            if !(2.0..=36.0).contains(&b) {
                return range_error("toString() radix must be between 2 and 36");
            }
            Ok(string(if b == 10.0 || !n.is_finite() { num_to_string(n) } else { radix(n, b as u32) }))
        }),
        ("toPrecision", |it, this, a| {
            let n = this_num(it, this)?;
            let p = int_arg(it, a, 0, 0.0)?.clamp(0.0, 100.0) as i32;
            if p == 0 || !n.is_finite() {
                return Ok(string(num_to_string(n)));
            }
            let s = format!("{n:.*e}", p as usize - 1);
            let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
            let e: i32 = e.parse().unwrap_or(0);
            Ok(string(if e < -6 || e >= p {
                format!("{m}e{}{e}", if e < 0 { "" } else { "+" })
            } else {
                format!("{n:.*}", (p - 1 - e) as usize)
            }))
        }),
        ("toLocaleString", |it, this, a| {
            let n = this_num(it, this)?;
            super::intl::number(it, n, &arg(a, 1))
        }),
        ("valueOf", |it, this, _| this_num(it, this).map(Value::Num)),
    ];
    let integer = |v: &Value| matches!(v, Value::Num(n) if n.is_finite() && n.fract() == 0.0);
    let (c, p) = class(it, "Number", ctor, protos, &[
        ("isFinite", |_, _, a| Ok(Value::Bool(matches!(a.first(), Some(Value::Num(n)) if n.is_finite())))),
        ("isNaN", |_, _, a| Ok(Value::Bool(matches!(a.first(), Some(Value::Num(n)) if n.is_nan())))),
        ("parseFloat", |it, _, a| parse_float(it, a)),
        ("parseInt", |it, _, a| parse_int(it, a)),
    ]);
    let f = it.native("isInteger", move |_, _, a| Ok(Value::Bool(integer(&arg(a, 0)))));
    put(&c, "isInteger", f);
    let max = 9_007_199_254_740_991.0;
    let f = it.native("isSafeInteger", move |_, _, a| Ok(Value::Bool(integer(&arg(a, 0)) && arg(a, 0).to_num().abs() <= max)));
    put(&c, "isSafeInteger", f);
    for (k, v) in [("MAX_SAFE_INTEGER", max), ("MIN_SAFE_INTEGER", -max), ("EPSILON", f64::EPSILON), ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", 5e-324), ("NaN", f64::NAN), ("POSITIVE_INFINITY", f64::INFINITY), ("NEGATIVE_INFINITY", f64::NEG_INFINITY)] {
        put(&c, k, Value::Num(v));
    }
    it.set_global("@@number", p);
    let w = it.window();
    methods(it, &w, &[
        ("parseFloat", |it, _, a| parse_float(it, a)),
        ("parseInt", |it, _, a| parse_int(it, a)),
        ("isNaN", |it, _, a| Ok(Value::Bool(it.to_number(&arg(a, 0))?.is_nan()))),
        ("isFinite", |it, _, a| Ok(Value::Bool(it.to_number(&arg(a, 0))?.is_finite()))),
    ]);
    let m = it.new_object();
    type UnaryMathOp = (&'static str, fn(f64) -> f64);
    let unary: [UnaryMathOp; 27] = [
        ("abs", f64::abs), ("floor", f64::floor), ("ceil", f64::ceil), ("trunc", f64::trunc), ("sqrt", f64::sqrt),
        ("cbrt", f64::cbrt), ("sin", f64::sin), ("cos", f64::cos), ("tan", f64::tan), ("asin", f64::asin),
        ("acos", f64::acos), ("atan", f64::atan), ("sinh", f64::sinh), ("cosh", f64::cosh), ("tanh", f64::tanh),
        ("asinh", f64::asinh), ("acosh", f64::acosh), ("atanh", f64::atanh), ("exp", f64::exp), ("expm1", f64::exp_m1),
        ("log", f64::ln), ("log2", f64::log2), ("log10", f64::log10), ("log1p", f64::ln_1p),
        ("fround", |n| f64::from(n as f32)),
        ("sign", |n| if n == 0.0 || n.is_nan() { n } else { n.signum() }),
        ("round", |n| if n.fract() == -0.5 { n.ceil() } else { n.round() }),
    ];
    for (name, op) in unary {
        let f = it.native(name, move |it, _, a| Ok(Value::Num(op(it.to_number(&arg(a, 0))?))));
        put(&m, name, f);
    }
    type FoldMathOp = (&'static str, f64, fn(f64, f64) -> f64);
    let folds: [FoldMathOp; 3] = [
        ("max", f64::NEG_INFINITY, |a, b| if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }),
        ("min", f64::INFINITY, |a, b| if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }),
        ("hypot", 0.0, f64::hypot),
    ];
    for (name, init, op) in folds {
        let f = it.native(name, move |it, _, a| {
            let mut acc = init;
            for v in a {
                acc = op(acc, it.to_number(v)?);
            }
            Ok(Value::Num(acc))
        });
        put(&m, name, f);
    }
    let int = |v: f64| str_to_num(&num_to_string(v)).rem_euclid(4_294_967_296.0) as u32;
    let f = it.native("imul", move |_, _, a| Ok(Value::Num(f64::from(int(arg(a, 0).to_num()).wrapping_mul(int(arg(a, 1).to_num())) as i32))));
    put(&m, "imul", f);
    methods(it, &m, &[
        ("pow", |it, _, a| Ok(Value::Num(it.to_number(&arg(a, 0))?.powf(it.to_number(&arg(a, 1))?)))),
        ("atan2", |it, _, a| Ok(Value::Num(it.to_number(&arg(a, 0))?.atan2(it.to_number(&arg(a, 1))?)))),
    ]);
    let seed = Cell::new(1);
    let f = it.native("random", move |_, _, _| Ok(Value::Num((splitmix(&seed) >> 11) as f64 / 9_007_199_254_740_992.0)));
    put(&m, "random", f);
    use std::f64::consts as k;
    for (n, v) in [("PI", k::PI), ("E", k::E), ("LN2", k::LN_2), ("LN10", k::LN_10), ("LOG2E", k::LOG2_E), ("LOG10E", k::LOG10_E), ("SQRT2", k::SQRT_2), ("SQRT1_2", k::FRAC_1_SQRT_2)] {
        put(&m, n, Value::Num(v));
    }
    it.set_global("Math", m);
}
