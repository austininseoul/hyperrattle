//! Standard library.
//!
//! Every intrinsic prototype is a real object. Primitives, arrays, functions and plain objects carry no
//! prototype link, so [`member`] resolves their misses through hidden `@@<class>` slots on the global object.
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use super::interp::Interp;
use super::value::{JsError, ObjRef, Object, ObjectKind, Value};

#[path = "builtins_array.rs"]
mod array;
#[path = "builtins_data.rs"]
mod data;
#[path = "builtins_date.rs"]
mod date;
#[path = "builtins_intl.rs"]
mod intl;
#[path = "builtins_json.rs"]
mod json;
#[path = "builtins_number.rs"]
mod number;
#[path = "builtins_object.rs"]
mod object;
#[path = "builtins_promise.rs"]
mod promise;
#[path = "builtins_string.rs"]
mod string;
#[path = "builtins_web.rs"]
mod web;

type R<T = Value> = Result<T, JsError>;
type Method = fn(&mut Interp, &Value, &[Value]) -> R;

const MAX_LEN: usize = 10_000_000;
/// Recursion bound of native walkers (JSON, clone, flat).
const MAX_DEPTH: usize = 200;
/// `setTimeout` chains longer than this are perpetual tickers and stop.
const MAX_TIMER_NESTING: u32 = 50;
const MAX_CONSOLE: usize = 10_000;

pub fn install(it: &mut Interp) {
    object::install(it);
    array::install(it);
    string::install(it);
    number::install(it);
    data::install(it);
    date::install(it);
    intl::install(it);
    json::install(it);
    promise::install(it);
    web::install(it);
    globals(it);
}

/// Prototype members for values without a prototype link.
pub fn member(it: &mut Interp, this: &Value, key: &str) -> Option<Value> {
    let slot = match this {
        Value::Undefined | Value::Null => return None,
        Value::Str(_) if this.type_of() == "symbol" => {
            if key == "description" {
                return Some(symbol_name(this).map_or(Value::Undefined, |s| Value::str(&s)));
            }
            "@@symbol"
        }
        Value::Str(_) => "@@string",
        Value::Num(_) => "@@number",
        Value::Bool(_) => "@@boolean",
        Value::Obj(o) => match &o.borrow().kind {
            ObjectKind::Array(_) => "@@array",
            ObjectKind::Native(_) if key == "length" => return Some(Value::Num(0.0)),
            ObjectKind::Native(_) | ObjectKind::Function(_) => "@@function",
            _ => "@@object",
        },
    };
    let found = lookup(it, slot, key).or_else(|| if slot == "@@object" { None } else { lookup(it, "@@object", key) });
    match found {
        Some(Value::Obj(o)) => {
            let getter = match &o.borrow().kind {
                ObjectKind::Accessor { get, .. } => get.clone(),
                _ => return Some(Value::Obj(o.clone())),
            };
            getter.and_then(|g| it.call(&g, this, &[]).ok())
        }
        None if key == "__proto__" => Some(object::proto_of(it, this)),
        found => found,
    }
}

fn lookup(it: &Interp, slot: &str, key: &str) -> Option<Value> {
    let Value::Obj(w) = it.window() else { return None };
    let w = w.borrow();
    let Some(Value::Obj(p)) = w.own(slot) else { return None };
    p.borrow().own(key).cloned()
}

fn intrinsic(it: &Interp, slot: &str) -> Value {
    let Value::Obj(w) = it.window() else { return Value::Undefined };
    let v = w.borrow().own(slot).cloned();
    v.unwrap_or_default()
}

/// Text of a `Symbol(...)` description.
fn symbol_name(v: &Value) -> Option<String> {
    let Value::Str(s) = v else { return None };
    let s = s.strip_prefix("@@")?;
    if let Some(rest) = s.strip_prefix("sym:") {
        return rest.split_once(':').map(|(_, d)| d.to_string());
    }
    Some(s.strip_prefix("for:").map_or_else(|| format!("Symbol.{s}"), str::to_string))
}

// ---- shared helpers --------------------------------------------------------------------------------------------

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or_default()
}

fn num(n: usize) -> Value {
    Value::Num(n as f64)
}

fn string(s: impl Into<Rc<str>>) -> Value {
    Value::Str(s.into())
}

fn type_error<T>(m: impl std::fmt::Display) -> R<T> {
    Err(JsError::new(format!("TypeError: {m}")))
}

fn range_error<T>(m: impl std::fmt::Display) -> R<T> {
    Err(JsError::new(format!("RangeError: {m}")))
}

/// Accounts for bulk native work against the step budget.
fn charge(it: &mut Interp, n: usize) -> R<()> {
    it.steps = it.steps.saturating_sub(n as u64 / 8);
    if it.steps == 0 { Err(JsError::new("step limit exceeded")) } else { Ok(()) }
}

fn put(target: &Value, key: &str, v: Value) {
    if let Value::Obj(o) = target {
        o.borrow_mut().put(key, v);
    }
}

fn own(target: &Value, key: &str) -> Option<Value> {
    let Value::Obj(o) = target else { return None };
    o.borrow().own(key).cloned()
}

fn hide(target: &Value) {
    if let Value::Obj(o) = target {
        o.borrow_mut().meta.hidden = true;
    }
}

fn set_proto(target: &Value, proto: &Value) {
    if let Value::Obj(o) = target {
        o.borrow_mut().proto = Interp::object_ref(proto);
    }
}

fn is_object(v: &Value) -> bool {
    matches!(v, Value::Obj(_))
}

/// `ToIntegerOrInfinity`; missing arguments give `default`.
fn int_arg(it: &mut Interp, args: &[Value], i: usize, default: f64) -> R<f64> {
    match args.get(i) {
        None | Some(Value::Undefined) => Ok(default),
        Some(v) => {
            let n = it.to_number(v)?;
            Ok(if n.is_nan() { 0.0 } else { n.trunc() })
        }
    }
}

/// Relative index argument clamped to `0..=len`.
fn rel_arg(it: &mut Interp, args: &[Value], i: usize, len: usize, default: usize) -> R<usize> {
    let n = int_arg(it, args, i, default as f64)?;
    Ok(if n < 0.0 { (len as f64 + n).max(0.0) as usize } else { n.min(len as f64) as usize })
}

fn callback(args: &[Value]) -> R {
    let f = arg(args, 0);
    if f.is_function() { Ok(f) } else { type_error(format!("{} is not a function", f.to_js_string())) }
}

/// Iterator over already collected items.
fn iterator(items: Vec<Value>) -> Value {
    let kind = ObjectKind::Generator { items, pos: 0, result: Value::Undefined };
    Value::Obj(Rc::new(RefCell::new(Object::new(kind, None))))
}

fn methods(it: &mut Interp, target: &Value, table: &[(&str, Method)]) {
    for (name, f) in table {
        let f = it.native(name, *f);
        put(target, name, f);
    }
}

/// Defines global constructor `name`; returns `(constructor, prototype)`.
fn class(
    it: &mut Interp,
    name: &str,
    ctor: impl Fn(&mut Interp, &Value, &[Value]) -> R + 'static,
    protos: &[(&str, Method)],
    statics: &[(&str, Method)],
) -> (Value, Value) {
    let c = it.native(name, ctor);
    let p = it.new_object();
    put(&c, "prototype", p.clone());
    put(&p, "constructor", c.clone());
    methods(it, &p, protos);
    methods(it, &c, statics);
    hide(&c);
    hide(&p);
    it.set_global(name, c.clone());
    (c, p)
}

/// True when a native constructor received the fresh object made by `new` / `super()`.
fn fresh(this: &Value) -> bool {
    let Value::Obj(o) = this else { return false };
    let o = o.borrow();
    matches!(o.kind, ObjectKind::Plain) && o.props.is_empty() && o.proto.is_some()
}

thread_local! {
    static MAILBOX: RefCell<Option<Rc<dyn Any>>> = const { RefCell::new(None) };
}

/// Attaches Rust state to an object. The object owns it through a native that hands it over via `MAILBOX`,
/// so the state is freed together with the object.
fn attach(it: &mut Interp, target: &Value, state: Rc<dyn Any>) {
    let f = it.native("", move |_, _, _| {
        MAILBOX.set(Some(state.clone()));
        Ok(Value::Undefined)
    });
    put(target, "@@data", f);
}

fn state<T: Any>(it: &mut Interp, v: &Value) -> Option<Rc<T>> {
    let Some(Value::Obj(slot)) = own(v, "@@data") else { return None };
    let f = match &slot.borrow().kind {
        ObjectKind::Native(f) => f.clone(),
        _ => return None,
    };
    f(it, &Value::Undefined, &[]).ok()?;
    MAILBOX.take()?.downcast().ok()
}

fn splitmix(seed: &Cell<u64>) -> u64 {
    let s = seed.get().wrapping_add(0x9e37_79b9_7f4a_7c15);
    seed.set(s);
    let z = (s ^ (s >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

// ---- global functions ------------------------------------------------------------------------------------------

fn globals(it: &mut Interp) {
    let w = it.window();
    let table: &[(&str, Method)] = &[
        ("encodeURIComponent", |it, _, a| encode(it, a, "-_.!~*'()")),
        ("encodeURI", |it, _, a| encode(it, a, "-_.!~*'();/?:@&=+$,#")),
        ("decodeURIComponent", |it, _, a| decode(it, a, "")),
        ("decodeURI", |it, _, a| decode(it, a, ";/?:@&=+$,#")),
        ("queueMicrotask", |it, _, a| {
            let f = callback(a)?;
            it.queue_job(f, Vec::new());
            Ok(Value::Undefined)
        }),
    ];
    methods(it, &w, table);
    timers(it);

    let console = it.new_object();
    for name in ["log", "info", "warn", "error", "debug", "trace", "dir", "table"] {
        let f = it.native(name, |it, _, args| {
            let mut parts = Vec::with_capacity(args.len());
            for v in args {
                parts.push(inspect(it, v)?);
            }
            if it.console.len() < MAX_CONSOLE {
                it.console.push(parts.join(" "));
            }
            Ok(Value::Undefined)
        });
        put(&console, name, f);
    }
    for name in ["group", "groupCollapsed", "groupEnd", "time", "timeEnd", "timeLog", "assert", "count", "clear"] {
        let f = it.native(name, |_, _, _| Ok(Value::Undefined));
        put(&console, name, f);
    }
    it.set_global("console", console);

    let performance = it.new_object();
    let zero: &[(&str, Method)] = &[
        ("now", |_, _, _| Ok(Value::Num(0.0))),
        ("mark", |_, _, _| Ok(Value::Undefined)),
        ("measure", |_, _, _| Ok(Value::Undefined)),
    ];
    methods(it, &performance, zero);
    put(&performance, "timeOrigin", Value::Num(0.0));
    it.set_global("performance", performance);

    let crypto = it.new_object();
    let seed = Rc::new(Cell::new(0x5eed_u64));
    let s = seed.clone();
    let f = it.native("getRandomValues", move |it, _, args| {
        let target = arg(args, 0);
        let bytes = it.get(&target, "BYTES_PER_ELEMENT")?.to_num();
        let bits = if bytes >= 1.0 { (bytes * 8.0).min(32.0) as u32 } else { 32 };
        if let Value::Obj(o) = &target
            && let ObjectKind::Array(a) = &mut o.borrow_mut().kind
        {
            for v in a {
                *v = Value::Num((splitmix(&s) >> (64 - bits)) as f64);
            }
        }
        Ok(target)
    });
    put(&crypto, "getRandomValues", f);
    let f = it.native("randomUUID", move |_, _, _| {
        let (a, b) = (splitmix(&seed), splitmix(&seed));
        let (hi, lo) = ((a & 0xfff) | 0x4000, ((b >> 48) & 0x3fff) | 0x8000);
        Ok(string(format!("{:08x}-{:04x}-{hi:04x}-{lo:04x}-{:012x}", a >> 32, (a >> 16) & 0xffff, b & 0xffff_ffff_ffff)))
    });
    put(&crypto, "randomUUID", f);
    it.set_global("crypto", crypto);
}

fn timers(it: &mut Interp) {
    let next = Rc::new(Cell::new(1_u32));
    let live: Rc<RefCell<HashSet<u32>>> = Rc::default();
    let level = Rc::new(Cell::new(0_u32));
    let (ids, pending) = (next.clone(), live.clone());
    let f = it.native("setTimeout", move |it, _, args| {
        let id = ids.replace(ids.get().wrapping_add(1));
        let f = arg(args, 0);
        let depth = level.get() + 1;
        if f.is_function() && depth <= MAX_TIMER_NESTING {
            pending.borrow_mut().insert(id);
            let (pending, level) = (pending.clone(), level.clone());
            let job = it.native("", move |it, _, args| {
                if !pending.borrow_mut().remove(&id) {
                    return Ok(Value::Undefined);
                }
                let outer = level.replace(depth);
                let r = it.call(&f, &Value::Undefined, args);
                level.set(outer);
                r
            });
            it.queue_job(job, args.get(2..).unwrap_or_default().to_vec());
        }
        Ok(Value::Num(f64::from(id)))
    });
    it.set_global("setTimeout", f);
    let f = it.native("setInterval", move |_, _, _| Ok(Value::Num(f64::from(next.replace(next.get().wrapping_add(1))))));
    it.set_global("setInterval", f);
    for name in ["clearTimeout", "clearInterval"] {
        let live = live.clone();
        let f = it.native(name, move |_, _, args| {
            live.borrow_mut().remove(&(arg(args, 0).to_num() as u32));
            Ok(Value::Undefined)
        });
        it.set_global(name, f);
    }
}

fn inspect(it: &mut Interp, v: &Value) -> R<String> {
    if !is_object(v) || v.is_function() {
        return Ok(v.to_js_string());
    }
    if own(v, "message").is_some() {
        return it.to_str(v);
    }
    match json::stringify(it, std::slice::from_ref(v)) {
        Ok(Value::Str(s)) => Ok(s.to_string()),
        _ => Ok(v.to_js_string()),
    }
}

fn encode(it: &mut Interp, args: &[Value], keep: &str) -> R {
    let s = it.to_str(&arg(args, 0))?;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || (b.is_ascii() && keep.contains(b as char)) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(string(out))
}

fn decode(it: &mut Interp, args: &[Value], keep: &str) -> R {
    let s = it.to_str(&arg(args, 0))?;
    let bad = || JsError::new("URIError: URI malformed");
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = tail.get(..2).and_then(|h| std::str::from_utf8(h).ok()).ok_or_else(bad)?;
        let v = u8::from_str_radix(hex, 16).map_err(|_| bad())?;
        if v.is_ascii() && keep.contains(v as char) {
            out.push(b'%');
            continue;
        }
        out.push(v);
        rest = tail.get(2..).unwrap_or_default();
    }
    String::from_utf8(out).map(string).map_err(|_| bad())
}

#[cfg(test)]
#[path = "builtins_tests.rs"]
mod tests;
