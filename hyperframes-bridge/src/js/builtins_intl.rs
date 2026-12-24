//! `en-US` `Intl.NumberFormat` / `Intl.DateTimeFormat`; `Number.prototype.toLocaleString` shares the formatter.
use super::*;

#[derive(Clone, Default)]
struct Format {
    percent: bool,
    currency: Option<String>,
    compact: bool,
    grouping: bool,
    sign_always: bool,
    min_int: usize,
    min: usize,
    max: usize,
    /// Compact notation without explicit fraction options keeps two significant digits.
    auto: bool,
    suffix: String,
}

fn options(it: &mut Interp, opts: &Value) -> R<Format> {
    let read = |it: &mut Interp, k: &str| -> R<Option<String>> {
        if !is_object(opts) {
            return Ok(None);
        }
        let v = it.get(opts, k)?;
        if v.is_nullish() { Ok(None) } else { it.to_str(&v).map(Some) }
    };
    let style = read(it, "style")?.unwrap_or_default();
    let mut f = Format { percent: style == "percent", min_int: 1, ..Format::default() };
    if style == "currency" {
        let code = read(it, "currency")?.map_or_else(|| "USD".into(), |c| c.to_uppercase());
        f.currency = Some(match code.as_str() {
            "USD" => "$".into(),
            "EUR" => "€".into(),
            "GBP" => "£".into(),
            "JPY" => "¥".into(),
            "INR" => "₹".into(),
            _ => format!("{code}\u{a0}"),
        });
    }
    if style == "unit" {
        let unit = read(it, "unit")?.unwrap_or_default();
        f.suffix = match unit.as_str() {
            "percent" => "%".into(),
            "celsius" => "°C".into(),
            "fahrenheit" => "°F".into(),
            "kilometer-per-hour" => " km/h".into(),
            "mile-per-hour" => " mph".into(),
            _ => format!(" {unit}"),
        };
    }
    f.compact = read(it, "notation")?.as_deref() == Some("compact");
    f.grouping = read(it, "useGrouping")?.as_deref() != Some("false");
    f.sign_always = matches!(read(it, "signDisplay")?.as_deref(), Some("always" | "exceptZero"));
    let digits = |v: Option<String>| v.map(|v| crate::js::value::str_to_num(&v).clamp(0.0, 100.0) as usize);
    let (min, max) = (digits(read(it, "minimumFractionDigits")?), digits(read(it, "maximumFractionDigits")?));
    f.min_int = digits(read(it, "minimumIntegerDigits")?).unwrap_or(1).clamp(1, 21);
    let base = match &f.currency {
        Some(c) if c == "¥" => 0,
        Some(_) if !f.compact => 2,
        _ => 0,
    };
    f.auto = f.compact && min.is_none() && max.is_none();
    f.min = min.unwrap_or_else(|| max.map_or(base, |m| m.min(base)));
    let default_max = if f.percent { 0 } else if f.currency.is_some() { base } else { 3 };
    f.max = max.unwrap_or(default_max).max(f.min);
    Ok(f)
}

/// `(type, text)` pieces of a formatted number.
fn parts(f: &Format, n: f64) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if n.is_nan() {
        return vec![("nan", "NaN".into())];
    }
    let mut v = n.abs() * if f.percent { 100.0 } else { 1.0 };
    let mut unit = "";
    if f.compact && v.is_finite() {
        for (scale, name) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")] {
            // Values that round up to the next unit (999_999 -> 1M) switch early.
            if v >= scale * 0.999_5 {
                (v, unit) = (v / scale, name);
                break;
            }
        }
    }
    let max = if f.auto { usize::from(v < 9.95) } else { f.max };
    let mut s = if v.is_finite() { super::number::fixed(v, max) } else { "∞".into() };
    while s.contains('.') && s.len() - s.find('.').unwrap_or(0) - 1 > f.min && s.ends_with('0') {
        s.pop();
    }
    let s = s.trim_end_matches('.');
    let zero = s.bytes().all(|b| b == b'0' || b == b'.');
    if n < 0.0 && !zero {
        out.push(("minusSign", "-".into()));
    } else if f.sign_always && !zero {
        out.push(("plusSign", "+".into()));
    }
    if let Some(c) = &f.currency {
        out.push(("currency", c.clone()));
    }
    let (int, frac) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    let int = if v.is_finite() { format!("{int:0>width$}", width = f.min_int) } else { int.to_string() };
    // Compact notation groups only from five integer digits.
    if f.grouping && v.is_finite() && (!f.compact || int.len() > 4) {
        for (i, group) in super::number::group(&int).split(',').enumerate() {
            if i > 0 {
                out.push(("group", ",".into()));
            }
            out.push(("integer", group.to_string()));
        }
    } else {
        out.push(("integer", int));
    }
    if let Some(frac) = frac {
        out.push(("decimal", ".".into()));
        out.push(("fraction", frac.to_string()));
    }
    if !unit.is_empty() {
        out.push(("compact", unit.into()));
    }
    if f.percent {
        out.push(("percentSign", "%".into()));
    }
    if !f.suffix.is_empty() {
        out.push(("unit", f.suffix.clone()));
    }
    out
}

fn text(f: &Format, n: f64) -> String {
    parts(f, n).into_iter().map(|p| p.1).collect()
}

pub(super) fn number(it: &mut Interp, n: f64, opts: &Value) -> R {
    let f = options(it, opts)?;
    Ok(string(text(&f, n)))
}

fn date_value(it: &mut Interp, v: &Value) -> R<f64> {
    match own(v, "@@ms") {
        Some(t) => Ok(t.to_num()),
        None if v.is_nullish() => Ok(0.0),
        None => it.to_number(v),
    }
}

pub(super) fn install(it: &mut Interp) {
    let intl = it.new_object();
    let number_format = it.native("NumberFormat", |it, this, a| {
        let f = Rc::new(options(it, &arg(a, 1))?);
        let out = if fresh(this) { this.clone() } else { it.new_object() };
        let g = f.clone();
        let format = it.native("format", move |it, _, a| Ok(string(text(&g, it.to_number(&arg(a, 0))?))));
        put(&out, "format", format);
        let to_parts = it.native("formatToParts", move |it, _, a| {
            let list = parts(&f, it.to_number(&arg(a, 0))?);
            let list = list.into_iter().map(|(kind, value)| {
                let o = it.new_object();
                put(&o, "type", Value::str(kind));
                put(&o, "value", string(value));
                o
            });
            let list = list.collect();
            Ok(it.new_array(list))
        });
        put(&out, "formatToParts", to_parts);
        Ok(out)
    });
    put(&intl, "NumberFormat", number_format);
    let date_format = it.native("DateTimeFormat", |it, this, a| {
        let opts = arg(a, 1);
        let out = if fresh(this) { this.clone() } else { it.new_object() };
        let o = opts.clone();
        let format = it.native("format", move |it, _, a| {
            let t = date_value(it, &arg(a, 0))?;
            super::date::locale(it, t, &o, true, false).map(string)
        });
        put(&out, "format", format);
        let resolved = it.native("resolvedOptions", |it, _, _| {
            let o = it.new_object();
            for (k, v) in [("locale", "en-US"), ("timeZone", "UTC"), ("calendar", "gregory")] {
                put(&o, k, Value::str(v));
            }
            Ok(o)
        });
        put(&out, "resolvedOptions", resolved);
        Ok(out)
    });
    put(&intl, "DateTimeFormat", date_format);
    hide(&intl);
    it.set_global("Intl", intl);
}
