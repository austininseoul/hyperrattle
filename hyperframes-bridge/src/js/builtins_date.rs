//! Deterministic `Date`: the clock is frozen at the epoch and local time is UTC.
use super::*;

const DAY: f64 = 86_400_000.0;
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Days since the epoch of a proleptic Gregorian date; `month` is 0-based and may be out of range.
fn days(year: f64, month: f64, day: f64) -> f64 {
    let y = year + (month / 12.0).floor();
    let m = month.rem_euclid(12.0) + 1.0;
    let y = if m <= 2.0 { y - 1.0 } else { y };
    let era = (y / 400.0).floor();
    let yoe = y - era * 400.0;
    let mp = (m + 9.0) % 12.0;
    let doy = ((153.0 * mp + 2.0) / 5.0).floor();
    let doe = yoe * 365.0 + (yoe / 4.0).floor() - (yoe / 100.0).floor() + doy;
    era * 146_097.0 + doe - 719_468.0 + day - 1.0
}

fn clip(ms: f64) -> f64 {
    if ms.is_finite() && ms.abs() <= 8.64e15 { ms.trunc() } else { f64::NAN }
}

/// `[year, month0, day, hour, minute, second, ms]`.
fn make(f: [f64; 7]) -> f64 {
    let [y, mo, d, h, mi, s, ms] = f;
    clip(days(y, mo, d) * DAY + h * 3_600_000.0 + mi * 60_000.0 + s * 1000.0 + ms)
}

fn split(t: f64) -> ([f64; 7], usize) {
    let z = (t / DAY).floor();
    let rest = t - z * DAY;
    let n = z + 719_468.0;
    let era = (n / 146_097.0).floor();
    let doe = n - era * 146_097.0;
    let yoe = ((doe - (doe / 1460.0).floor() + (doe / 36524.0).floor() - (doe / 146_096.0).floor()) / 365.0).floor();
    let doy = doe - (365.0 * yoe + (yoe / 4.0).floor() - (yoe / 100.0).floor());
    let mp = ((5.0 * doy + 2.0) / 153.0).floor();
    let d = doy - ((153.0 * mp + 2.0) / 5.0).floor() + 1.0;
    let m = if mp < 10.0 { mp + 3.0 } else { mp - 9.0 };
    let y = yoe + era * 400.0 + f64::from(u8::from(m <= 2.0));
    let fields = [y, m - 1.0, d, (rest / 3_600_000.0).floor(), (rest / 60_000.0).floor() % 60.0,
        (rest / 1000.0).floor() % 60.0, rest % 1000.0];
    (fields, (z + 4.0).rem_euclid(7.0) as usize)
}

/// ISO 8601 and `[Weekday] Month D, YYYY [HH:MM[:SS]]`; a missing zone means UTC.
pub(super) fn parse(s: &str) -> f64 {
    let s = s.trim();
    parse_iso(s).or_else(|| parse_words(s)).map_or(f64::NAN, clip)
}

fn digits(s: &str) -> Option<f64> {
    (!s.is_empty() && s.len() <= 9 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

fn clock(s: &str) -> Option<f64> {
    let mut p = s.split(':');
    let h = digits(p.next()?)?;
    let m = digits(p.next()?)?;
    let sec = match p.next() {
        Some(v) => v.parse::<f64>().ok().filter(|v| (0.0..61.0).contains(v))?,
        None => 0.0,
    };
    (p.next().is_none() && h <= 24.0 && m < 60.0).then(|| h * 3_600_000.0 + m * 60_000.0 + (sec * 1000.0).floor())
}

fn parse_iso(s: &str) -> Option<f64> {
    let (date, time) = s.split_once(['T', ' ']).map_or((s, None), |(d, t)| (d, Some(t)));
    let mut p = date.split(['-', '/']);
    let y = p.next().filter(|y| y.len() == 4).and_then(digits)?;
    let mo = p.next().map_or(Some(1.0), digits)?;
    let d = p.next().map_or(Some(1.0), digits)?;
    if p.next().is_some() || !(1.0..=12.0).contains(&mo) || !(1.0..=31.0).contains(&d) {
        return None;
    }
    let mut ms = days(y, mo - 1.0, d) * DAY;
    if let Some(t) = time {
        let t = t.strip_suffix(['Z', 'z']).unwrap_or(t);
        let (t, offset) = match t.find(['+', '-']) {
            Some(i) => {
                let (t, z) = t.split_at_checked(i)?;
                let sign = if z.starts_with('-') { -1.0 } else { 1.0 };
                let z = z.get(1..)?.replace(':', "");
                let (h, m) = z.split_at_checked(2)?;
                (t, sign * (digits(h)? * 3_600_000.0 + digits(m)? * 60_000.0))
            }
            None => (t, 0.0),
        };
        ms += clock(t)? - offset;
    }
    Some(ms)
}

fn parse_words(s: &str) -> Option<f64> {
    let (mut month, mut nums, mut time) = (None, Vec::new(), 0.0);
    for w in s.split([' ', ',']).filter(|w| !w.is_empty()) {
        if let Some(n) = digits(w) {
            nums.push(n);
        } else if w.contains(':') {
            time = clock(w)?;
        } else if let Some(m) = MONTHS.iter().position(|m| w.len() >= 3 && m.starts_with(w)) {
            month = Some(m);
        } else if !WEEKDAYS.iter().any(|d| w.len() >= 3 && d.starts_with(w)) && !matches!(w, "GMT" | "UTC") {
            return None;
        }
    }
    let [d, y] = nums.get(..2)?.try_into().ok()?;
    Some(days(y, month? as f64, d) * DAY + time)
}

fn time(_: &mut Interp, this: &Value) -> R<f64> {
    match own(this, "@@ms") {
        Some(Value::Num(n)) => Ok(n),
        _ => type_error("this is not a Date object"),
    }
}

fn iso(t: f64) -> R<String> {
    if t.is_nan() {
        return range_error("Invalid time value");
    }
    let ([y, mo, d, h, mi, s, ms], _) = split(t);
    let year = if (0.0..=9999.0).contains(&y) { format!("{y:04}") } else { format!("{y:+07}") };
    Ok(format!("{year}-{:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}Z", mo + 1.0))
}

/// `toString` family: `kind` 0 = full, 1 = date, 2 = time.
fn plain(t: f64, kind: u8) -> String {
    if t.is_nan() {
        return "Invalid Date".into();
    }
    let ([y, mo, d, h, mi, s, _], wd) = split(t);
    let short = |n: &str| n.get(..3).unwrap_or(n).to_string();
    let date = format!("{} {} {d:02} {y:04}", short(WEEKDAYS.get(wd).unwrap_or(&"")),
        short(MONTHS.get(mo as usize).unwrap_or(&"")));
    let clock = format!("{h:02}:{mi:02}:{s:02} GMT+0000 (Coordinated Universal Time)");
    match kind {
        1 => date,
        2 => clock,
        _ => format!("{date} {clock}"),
    }
}

/// `en-US` rendering following `Intl.DateTimeFormat` options; `date` / `clock` select the default parts.
pub(super) fn locale(it: &mut Interp, t: f64, opts: &Value, date: bool, clock: bool) -> R<String> {
    if t.is_nan() {
        return Ok("Invalid Date".into());
    }
    let o = |it: &mut Interp, k: &str| -> R<String> {
        if !is_object(opts) {
            return Ok(String::new());
        }
        let v = it.get(opts, k)?;
        if v.is_nullish() { Ok(String::new()) } else { it.to_str(&v) }
    };
    let (ds, ts) = (o(it, "dateStyle")?, o(it, "timeStyle")?);
    let (mut wd, mut mo, mut d, mut y) = (o(it, "weekday")?, o(it, "month")?, o(it, "day")?, o(it, "year")?);
    let (mut h, mut mi, mut s) = (o(it, "hour")?, o(it, "minute")?, o(it, "second")?);
    let twelve = !matches!(if is_object(opts) { it.get(opts, "hour12")? } else { Value::Undefined }, Value::Bool(false))
        && o(it, "hourCycle")? != "h23";
    if !ds.is_empty() {
        let pick = |a: &str, b: &str, c: &str| match ds.as_str() {
            "full" | "long" => a.to_string(),
            "medium" => b.to_string(),
            _ => c.to_string(),
        };
        (mo, d, y) = (pick("long", "short", "numeric"), "numeric".into(), pick("numeric", "numeric", "2-digit"));
        wd = if ds == "full" { "long".into() } else { String::new() };
    }
    if !ts.is_empty() {
        (h, mi) = ("numeric".into(), "2-digit".into());
        s = if ts == "short" { String::new() } else { "2-digit".into() };
    }
    if [&wd, &mo, &d, &y, &h, &mi, &s].iter().all(|v| v.is_empty()) {
        if date {
            (mo, d, y) = ("numeric".into(), "numeric".into(), "numeric".into());
        }
        if clock {
            (h, mi, s) = ("numeric".into(), "2-digit".into(), "2-digit".into());
        }
    }
    let ([year, month, day, hour, minute, second, _], weekday) = split(t);
    let name = |list: &[&str], i: usize, style: &str| {
        let n = list.get(i).copied().unwrap_or_default();
        match style {
            "long" => n.to_string(),
            "narrow" => n.chars().take(1).collect(),
            _ => n.chars().take(3).collect(),
        }
    };
    let pad = |v: f64, style: &str| if style == "2-digit" { format!("{v:02}") } else { format!("{v}") };
    let year = if y == "2-digit" { pad(year.rem_euclid(100.0), "2-digit") } else { format!("{year}") };
    let words = matches!(mo.as_str(), "long" | "short" | "narrow");
    let mut head = String::new();
    if words {
        head = name(&MONTHS, month as usize, &mo);
        if !d.is_empty() {
            head.push_str(&format!(" {}", pad(day, &d)));
        }
        if !y.is_empty() {
            head.push_str(if d.is_empty() { " " } else { ", " });
            head.push_str(&year);
        }
    } else {
        let mut parts = Vec::new();
        if !mo.is_empty() {
            parts.push(pad(month + 1.0, &mo));
        }
        if !d.is_empty() {
            parts.push(pad(day, &d));
        }
        if !y.is_empty() {
            parts.push(year);
        }
        head.push_str(&parts.join("/"));
    }
    if !wd.is_empty() {
        let w = name(&WEEKDAYS, weekday, &wd);
        head = if head.is_empty() { w } else { format!("{w}, {head}") };
    }
    let mut tail = String::new();
    if !h.is_empty() || !mi.is_empty() {
        let shown = if twelve { (hour + 11.0) % 12.0 + 1.0 } else { hour };
        if !h.is_empty() {
            tail = pad(shown, if twelve { &h } else { "2-digit" });
        }
        if !mi.is_empty() {
            tail.push_str(&format!("{}{minute:02}", if tail.is_empty() { "" } else { ":" }));
        }
        if !s.is_empty() {
            tail.push_str(&format!(":{second:02}"));
        }
        if twelve && !h.is_empty() {
            tail.push_str(if hour < 12.0 { " AM" } else { " PM" });
        }
    }
    let joint = if head.is_empty() || tail.is_empty() { "" } else if words && !ds.is_empty() { " at " } else { ", " };
    Ok(format!("{head}{joint}{tail}"))
}

fn from_args(it: &mut Interp, a: &[Value]) -> R<f64> {
    let mut f = [1970.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (slot, v) in f.iter_mut().zip(a) {
        *slot = it.to_number(v)?.trunc();
    }
    if (0.0..100.0).contains(&f[0]) {
        f[0] += 1900.0;
    }
    Ok(make(f))
}

/// Replaces fields `first..` (at most `count`) with the arguments.
fn update(it: &mut Interp, this: &Value, a: &[Value], first: usize, count: usize) -> R {
    let t = time(it, this)?;
    let (mut f, _) = split(if t.is_nan() && first == 0 { 0.0 } else { t });
    for (i, v) in a.iter().take(count).enumerate() {
        let n = it.to_number(v)?.trunc();
        if let Some(slot) = f.get_mut(first + i) {
            *slot = n;
        }
    }
    let t = if a.is_empty() { f64::NAN } else { make(f) };
    put(this, "@@ms", Value::Num(t));
    Ok(Value::Num(t))
}

fn field(it: &mut Interp, this: &Value, i: usize) -> R {
    let t = time(it, this)?;
    let (f, wd) = split(t);
    let v = f.get(i).copied().unwrap_or(wd as f64);
    Ok(Value::Num(if t.is_nan() { f64::NAN } else { v }))
}

pub(super) fn install(it: &mut Interp) {
    let ctor = |it: &mut Interp, this: &Value, a: &[Value]| {
        if !fresh(this) {
            return Ok(string(plain(0.0, 0)));
        }
        let t = match a {
            [] => 0.0,
            [v] => match own(v, "@@ms") {
                Some(t) => t.to_num(),
                None => match v {
                    Value::Str(s) => parse(s),
                    v => clip(it.to_number(v)?),
                },
            },
            _ => from_args(it, a)?,
        };
        put(this, "@@ms", Value::Num(t));
        Ok(Value::Undefined)
    };
    let protos: &[(&str, Method)] = &[
        ("getTime", |it, t, _| time(it, t).map(Value::Num)),
        ("valueOf", |it, t, _| time(it, t).map(Value::Num)),
        ("getTimezoneOffset", |_, _, _| Ok(Value::Num(0.0))),
        ("setTime", |it, t, a| {
            let n = clip(it.to_number(&arg(a, 0))?);
            time(it, t)?;
            put(t, "@@ms", Value::Num(n));
            Ok(Value::Num(n))
        }),
        ("toISOString", |it, t, _| iso(time(it, t)?).map(string)),
        ("toJSON", |it, t, _| {
            let v = time(it, t)?;
            if v.is_nan() { Ok(Value::Null) } else { iso(v).map(string) }
        }),
        ("toString", |it, t, _| Ok(string(plain(time(it, t)?, 0)))),
        ("toDateString", |it, t, _| Ok(string(plain(time(it, t)?, 1)))),
        ("toTimeString", |it, t, _| Ok(string(plain(time(it, t)?, 2)))),
        ("toUTCString", |it, t, _| {
            let v = time(it, t)?;
            if v.is_nan() {
                return Ok(string("Invalid Date"));
            }
            let ([y, mo, d, h, mi, s, _], wd) = split(v);
            let (w, m) = (WEEKDAYS.get(wd).and_then(|w| w.get(..3)), MONTHS.get(mo as usize).and_then(|m| m.get(..3)));
            let (w, m) = (w.unwrap_or_default(), m.unwrap_or_default());
            Ok(string(format!("{w}, {d:02} {m} {y:04} {h:02}:{mi:02}:{s:02} GMT")))
        }),
        ("toLocaleDateString", |it, t, a| {
            let v = time(it, t)?;
            locale(it, v, &arg(a, 1), true, false).map(string)
        }),
        ("toLocaleTimeString", |it, t, a| {
            let v = time(it, t)?;
            locale(it, v, &arg(a, 1), false, true).map(string)
        }),
        ("toLocaleString", |it, t, a| {
            let v = time(it, t)?;
            locale(it, v, &arg(a, 1), true, true).map(string)
        }),
    ];
    let statics: &[(&str, Method)] = &[
        ("now", |_, _, _| Ok(Value::Num(0.0))),
        ("parse", |it, _, a| Ok(Value::Num(parse(&it.to_str(&arg(a, 0))?)))),
        ("UTC", |it, _, a| from_args(it, a).map(Value::Num)),
    ];
    let (_, p) = class(it, "Date", ctor, protos, statics);
    let accessors: &[(&str, Method)] = &[
        ("FullYear", |it, t, _| field(it, t, 0)),
        ("Month", |it, t, _| field(it, t, 1)),
        ("Date", |it, t, _| field(it, t, 2)),
        ("Hours", |it, t, _| field(it, t, 3)),
        ("Minutes", |it, t, _| field(it, t, 4)),
        ("Seconds", |it, t, _| field(it, t, 5)),
        ("Milliseconds", |it, t, _| field(it, t, 6)),
        ("Day", |it, t, _| field(it, t, 7)),
    ];
    for (name, get) in accessors {
        for prefix in ["get", "getUTC"] {
            let n = format!("{prefix}{name}");
            let f = it.native(&n, *get);
            put(&p, &n, f);
        }
    }
    let setters: &[(&str, Method)] = &[
        ("FullYear", |it, t, a| update(it, t, a, 0, 3)),
        ("Month", |it, t, a| update(it, t, a, 1, 2)),
        ("Date", |it, t, a| update(it, t, a, 2, 1)),
        ("Hours", |it, t, a| update(it, t, a, 3, 4)),
        ("Minutes", |it, t, a| update(it, t, a, 4, 3)),
        ("Seconds", |it, t, a| update(it, t, a, 5, 2)),
        ("Milliseconds", |it, t, a| update(it, t, a, 6, 1)),
    ];
    for (name, set) in setters {
        for prefix in ["set", "setUTC"] {
            let n = format!("{prefix}{name}");
            let f = it.native(&n, *set);
            put(&p, &n, f);
        }
    }
}
