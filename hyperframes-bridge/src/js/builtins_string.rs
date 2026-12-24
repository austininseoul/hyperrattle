//! String and RegExp. Indices count Unicode scalar values, like the evaluator.
use super::*;
use crate::js::regex::{Captures, Regex};

fn text(it: &mut Interp, this: &Value) -> R<Vec<char>> {
    let v = own(this, "@@prim").unwrap_or_else(|| this.clone());
    let s: Vec<char> = it.to_str(&v)?.chars().collect();
    charge(it, s.len())?;
    Ok(s)
}

fn cut(s: &[char], a: usize, b: usize) -> Value {
    string(s.get(a..b).unwrap_or_default().iter().collect::<String>())
}

fn find(s: &[char], pat: &[char], from: usize) -> Option<usize> {
    (from..=s.len().checked_sub(pat.len())?).find(|&i| s[i..].starts_with(pat))
}

fn result(it: &mut Interp, re: &Regex, s: &[char], c: &Captures) -> R {
    let items: Vec<Value> = c.iter().map(|g| g.map_or(Value::Undefined, |(a, b)| cut(s, a, b))).collect();
    let mut groups = Value::Undefined;
    if !re.names().is_empty() {
        groups = it.new_object();
        for (n, i) in re.names() {
            put(&groups, n, arg(&items, *i));
        }
    }
    let out = it.new_array(items);
    put(&out, "index", num(c.first().copied().flatten().map_or(0, |g| g.0)));
    put(&out, "input", cut(s, 0, s.len()));
    put(&out, "groups", groups);
    Ok(out)
}

/// Matches of a string or RegExp pattern; all of them when `all`.
fn matches(it: &mut Interp, pat: &Value, s: &[char], all: bool) -> R<Vec<Captures>> {
    let mut out = Vec::new();
    let re = state::<Regex>(it, pat);
    let lit = if re.is_none() { text(it, pat)? } else { Vec::new() };
    let mut from = 0;
    while from <= s.len() {
        let hit = match &re {
            Some(re) => re.search(s, from),
            None => find(s, &lit, from).map(|i| vec![Some((i, i + lit.len()))]),
        };
        let Some(c) = hit else { break };
        let (a, b) = c.first().copied().flatten().unwrap_or((from, from));
        from = if a == b { b + 1 } else { b };
        out.push(c);
        charge(it, 8)?;
        if !all {
            break;
        }
    }
    Ok(out)
}

fn expand(t: &[char], s: &[char], c: &Captures, re: Option<&Regex>, out: &mut String) {
    let group = |i: usize| c.get(i).copied().flatten().map(|(a, b)| s[a..b].iter().collect::<String>()).unwrap_or_default();
    let mut i = 0;
    while i < t.len() {
        let next = t.get(i + 1).copied().unwrap_or(' ');
        if t[i] == '$' && next == '$' {
            out.push('$');
            i += 2;
        } else if t[i] == '$' && next == '&' {
            out.push_str(&group(0));
            i += 2;
        } else if t[i] == '$' && let Some(d) = next.to_digit(10).map(|d| d as usize).filter(|d| *d > 0 && *d < c.len()) {
            out.push_str(&group(d));
            i += 2;
        } else if t[i] == '$' && next == '<' && let (Some(re), Some(e)) = (re, find(t, &['>'], i)) {
            let name: String = t[i + 2..e].iter().collect();
            if let Some(g) = re.names().iter().find(|n| n.0 == name) {
                out.push_str(&group(g.1));
            }
            i = e + 1;
        } else {
            out.push(t[i]);
            i += 1;
        }
    }
}

fn replace(it: &mut Interp, this: &Value, a: &[Value], all: bool) -> R {
    let (s, pat, with) = (text(it, this)?, arg(a, 0), arg(a, 1));
    let re = state::<Regex>(it, &pat);
    let all = re.as_ref().map_or(all, |r| r.global);
    let template = if with.is_function() { Vec::new() } else { text(it, &with)? };
    let (mut out, mut at) = (String::new(), 0);
    for c in matches(it, &pat, &s, all)? {
        let (x, y) = c.first().copied().flatten().unwrap_or((at, at));
        out.extend(&s[at..x]);
        at = y;
        if with.is_function() {
            let mut args: Vec<Value> = c.iter().map(|g| g.map_or(Value::Undefined, |(a, b)| cut(&s, a, b))).collect();
            args.extend([num(x), cut(&s, 0, s.len())]);
            let r = it.call(&with, &Value::Undefined, &args)?;
            out.push_str(&it.to_str(&r)?);
        } else {
            expand(&template, &s, &c, re.as_deref(), &mut out);
        }
    }
    out.extend(&s[at..]);
    Ok(string(out))
}

fn pad(it: &mut Interp, this: &Value, a: &[Value], start: bool) -> R {
    let s = text(it, this)?;
    let n = int_arg(it, a, 0, 0.0)?.clamp(0.0, MAX_LEN as f64) as usize;
    let fill = if a.len() < 2 { vec![' '] } else { text(it, &arg(a, 1))? };
    let p: String = fill.iter().cycle().take(n.saturating_sub(s.len())).collect();
    let s: String = s.iter().collect();
    Ok(string(if start { p + &s } else { s + &p }))
}

fn exec(it: &mut Interp, this: &Value, a: &[Value]) -> R {
    let Some(re) = state::<Regex>(it, this) else { return type_error("receiver is not a RegExp") };
    let s = text(it, &arg(a, 0))?;
    let sticky = re.global || re.sticky;
    let from = if sticky { it.get(this, "lastIndex")?.to_num().max(0.0) as usize } else { 0 };
    let hit = if from > s.len() { None } else { re.search(&s, from) };
    if sticky {
        put(this, "lastIndex", num(hit.as_ref().and_then(|c| c.first().copied().flatten()).map_or(0, |g| g.1)));
    }
    hit.map_or(Ok(Value::Null), |c| result(it, &re, &s, &c))
}

const PROTO: &[(&str, Method)] = &[
    ("toString", |it, t, _| text(it, t).map(|s| cut(&s, 0, s.len()))),
    ("valueOf", |it, t, _| text(it, t).map(|s| cut(&s, 0, s.len()))),
    ("toUpperCase", |it, t, _| Ok(string(it.to_str(t)?.to_uppercase()))),
    ("toLowerCase", |it, t, _| Ok(string(it.to_str(t)?.to_lowercase()))),
    ("trim", |it, t, _| Ok(string(it.to_str(t)?.trim()))),
    ("trimStart", |it, t, _| Ok(string(it.to_str(t)?.trim_start()))),
    ("trimEnd", |it, t, _| Ok(string(it.to_str(t)?.trim_end()))),
    ("padStart", |it, t, a| pad(it, t, a, true)),
    ("padEnd", |it, t, a| pad(it, t, a, false)),
    ("replace", |it, t, a| replace(it, t, a, false)),
    ("replaceAll", |it, t, a| replace(it, t, a, true)),
    ("charAt", |it, t, a| { let (s, i) = (text(it, t)?, int_arg(it, a, 0, 0.0)?); Ok(if i < 0.0 { string("") } else { cut(&s, i as usize, (i as usize).saturating_add(1)) }) }),
    ("charCodeAt", |it, t, a| { let (s, i) = (text(it, t)?, int_arg(it, a, 0, 0.0)?); Ok(Value::Num(s.get(i as usize).map_or(f64::NAN, |c| f64::from(*c as u32)))) }),
    ("codePointAt", |it, t, a| { let (s, i) = (text(it, t)?, int_arg(it, a, 0, 0.0)?); Ok(s.get(i as usize).map_or(Value::Undefined, |c| Value::Num(f64::from(*c as u32)))) }),
    ("slice", |it, t, a| { let s = text(it, t)?; let n = s.len(); let (x, y) = (rel_arg(it, a, 0, n, 0)?, rel_arg(it, a, 1, n, n)?); Ok(cut(&s, x, y)) }),
    ("substring", |it, t, a| { let s = text(it, t)?; let n = s.len() as f64; let (x, y) = (int_arg(it, a, 0, 0.0)?.clamp(0.0, n), int_arg(it, a, 1, n)?.clamp(0.0, n)); Ok(cut(&s, x.min(y) as usize, x.max(y) as usize)) }),
    ("indexOf", |it, t, a| { let (s, p) = (text(it, t)?, text(it, &arg(a, 0))?); let f = rel_arg(it, a, 1, s.len(), 0)?; Ok(find(&s, &p, f).map_or(Value::Num(-1.0), num)) }),
    ("includes", |it, t, a| { let (s, p) = (text(it, t)?, text(it, &arg(a, 0))?); Ok(Value::Bool(find(&s, &p, 0).is_some())) }),
    ("lastIndexOf", |it, t, a| {
        let s: Vec<char> = it.to_str(t)?.chars().collect();
        let p: Vec<char> = it.to_str(&arg(a, 0))?.chars().collect();
        let from = match a.get(1) {
            Some(v) => it.to_number(v)?,
            None => f64::NAN,
        };
        let from = if from.is_nan() { s.len() } else { from.clamp(0.0, s.len() as f64) as usize };
        charge(it, s.len().saturating_mul(p.len().max(1)))?;
        let at = (0..=from).rev().find(|&i| s.get(i..).is_some_and(|r| r.starts_with(&p)));
        Ok(at.map_or(Value::Num(-1.0), num))
    }),
    ("localeCompare", |it, t, a| {
        let (s, p) = (it.to_str(t)?, it.to_str(&arg(a, 0))?);
        let order = s.to_lowercase().cmp(&p.to_lowercase()).then_with(|| p.cmp(&s));
        Ok(Value::Num(f64::from(order as i8)))
    }),
    ("at", |it, t, a| {
        let s: Vec<char> = it.to_str(t)?.chars().collect();
        let i = int_arg(it, a, 0, 0.0)?;
        let i = if i < 0.0 { i + s.len() as f64 } else { i };
        let c = (i >= 0.0).then(|| s.get(i as usize)).flatten();
        Ok(c.map_or(Value::Undefined, |c| string(c.to_string())))
    }),
    ("concat", |it, t, a| {
        let mut s = it.to_str(t)?;
        for v in a {
            s.push_str(&it.to_str(v)?);
            if s.len() > MAX_LEN {
                return range_error("Invalid string length");
            }
        }
        Ok(string(s))
    }),
    ("startsWith", |it, t, a| { let (s, p) = (text(it, t)?, text(it, &arg(a, 0))?); Ok(Value::Bool(s.starts_with(&p))) }),
    ("endsWith", |it, t, a| { let (s, p) = (text(it, t)?, text(it, &arg(a, 0))?); Ok(Value::Bool(s.ends_with(&p))) }),
    ("repeat", |it, t, a| { let (s, n) = (it.to_str(t)?, int_arg(it, a, 0, 0.0)?); if n < 0.0 || n * s.len() as f64 > MAX_LEN as f64 { return range_error("Invalid count value"); } Ok(string(s.repeat(n as usize))) }),
    ("split", |it, t, a| {
        let s = text(it, t)?;
        let limit = int_arg(it, a, 1, MAX_LEN as f64)?.max(0.0) as usize;
        let (mut out, mut at) = (Vec::new(), 0);
        if !arg(a, 0).is_nullish() {
            for c in matches(it, &arg(a, 0), &s, true)? {
                let (x, y) = c.first().copied().flatten().unwrap_or((0, 0));
                if x == y && (x == 0 || x >= s.len()) { continue; }
                out.push(cut(&s, at, x));
                out.extend(c.iter().skip(1).map(|g| g.map_or(Value::Undefined, |(a, b)| cut(&s, a, b))));
                at = y;
            }
        }
        out.push(cut(&s, at, s.len()));
        out.truncate(limit);
        Ok(it.new_array(out))
    }),
    ("match", |it, t, a| {
        let mut pat = arg(a, 0);
        if state::<Regex>(it, &pat).is_none() { let c = it.global("RegExp"); pat = it.construct(&c, &[pat])?; }
        let Some(re) = state::<Regex>(it, &pat) else { return Ok(Value::Null) };
        let s = text(it, t)?;
        let hits = matches(it, &pat, &s, re.global)?;
        let Some(first) = hits.first() else { return Ok(Value::Null) };
        if !re.global { return result(it, &re, &s, first); }
        Ok(it.new_array(hits.iter().filter_map(|c| c.first().copied().flatten()).map(|(a, b)| cut(&s, a, b)).collect()))
    }),
    ("matchAll", |it, t, a| {
        let s = text(it, t)?;
        let Some(re) = state::<Regex>(it, &arg(a, 0)) else { return type_error("matchAll requires a RegExp") };
        let hits = matches(it, &arg(a, 0), &s, true)?;
        Ok(iterator(hits.iter().map(|c| result(it, &re, &s, c)).collect::<R<_>>()?))
    }),
];

pub(super) fn install(it: &mut Interp) {
    let ctor = |it: &mut Interp, this: &Value, a: &[Value]| {
        let v = string(if a.is_empty() { String::new() } else { it.to_str(&arg(a, 0))? });
        if fresh(this) { put(this, "@@prim", v.clone()); }
        Ok(v)
    };
    let code: Method = |_, _, a| Ok(string(a.iter().filter_map(|v| char::from_u32(v.to_num() as u32)).collect::<String>()));
    let (_, p) = class(it, "String", ctor, PROTO, &[("fromCharCode", code), ("fromCodePoint", code)]);
    it.set_global("@@string", p);
    class(it, "RegExp", |it, this, a| {
        if !fresh(this) { let c = it.global("RegExp"); return it.construct(&c, a); }
        let old = own(&arg(a, 0), "source");
        let src = it.to_str(&old.unwrap_or_else(|| arg(a, 0)))?;
        let flags = match a.get(1) { Some(f) if !f.is_nullish() => it.to_str(f)?, _ => own(&arg(a, 0), "flags").map(|f| f.to_js_string()).unwrap_or_default() };
        let re = Regex::new(&src, &flags).map_err(|e| JsError::new(format!("SyntaxError: {e}")))?;
        put(this, "global", Value::Bool(re.global));
        put(this, "source", string(src));
        put(this, "flags", string(flags));
        put(this, "lastIndex", num(0));
        attach(it, this, Rc::new(re));
        hide(this);
        Ok(Value::Undefined)
    }, &[("exec", exec), ("test", |it, t, a| Ok(Value::Bool(is_object(&exec(it, t, a)?)))),
        ("toString", |it, t, _| Ok(string(format!("/{}/{}", it.get(t, "source")?.to_js_string(), it.get(t, "flags")?.to_js_string()))))], &[]);
}
