//! `structuredClone`, `URLSearchParams`, `atob` / `btoa`, `TextEncoder` and typed arrays.
use super::*;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn btoa(it: &mut Interp, _: &Value, a: &[Value]) -> R {
    let s = it.to_str(&arg(a, 0))?;
    charge(it, s.len())?;
    let bytes: Option<Vec<u8>> = s.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    let Some(bytes) = bytes else { return range_error("btoa: character outside of the Latin1 range") };
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            let ch = B64.get((n >> (18 - 6 * i)) as usize & 63).copied().map_or('=', char::from);
            out.push(if i <= c.len() { ch } else { '=' });
        }
    }
    Ok(string(out))
}

fn atob(it: &mut Interp, _: &Value, a: &[Value]) -> R {
    let s = it.to_str(&arg(a, 0))?;
    charge(it, s.len())?;
    let (mut acc, mut bits, mut out) = (0u32, 0, String::new());
    for c in s.chars().filter(|c| !c.is_ascii_whitespace() && *c != '=') {
        let Some(v) = B64.iter().position(|&b| char::from(b) == c) else {
            return range_error("atob: the string is not correctly encoded");
        };
        acc = (acc << 6 | v as u32) & 0xfff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(char::from((acc >> bits) as u8));
        }
    }
    Ok(string(out))
}

fn clone(it: &mut Interp, v: &Value, seen: &mut Vec<(ObjRef, Value)>, depth: usize) -> R {
    let Value::Obj(o) = v else { return Ok(v.clone()) };
    if let Some((_, copy)) = seen.iter().find(|s| Rc::ptr_eq(&s.0, o)) {
        return Ok(copy.clone());
    }
    if v.is_function() || v.as_host().is_some() {
        return type_error("structuredClone: value could not be cloned");
    }
    if depth > MAX_DEPTH || seen.len() > 10_000 {
        return range_error("Maximum call stack size exceeded");
    }
    charge(it, 16)?;
    let is_array = v.as_array().is_some();
    let proto = o.borrow().proto.clone();
    let map = it.global("Map");
    let set = it.global("Set");
    let is_map = it.get(&map, "prototype")?;
    let is_set = it.get(&set, "prototype")?;
    let like = |p: &Value| matches!((p, &proto), (Value::Obj(a), Some(b)) if Rc::ptr_eq(a, b));
    if like(&is_map) || like(&is_set) {
        let map_like = like(&is_map);
        let out = it.construct(if map_like { &map } else { &set }, &[])?;
        seen.push((o.clone(), out.clone()));
        let add = it.get(&out, if map_like { "set" } else { "add" })?;
        for e in it.iterate(v)? {
            if map_like {
                let (k, x) = (it.get(&e, "0")?, it.get(&e, "1")?);
                let (k, x) = (clone(it, &k, seen, depth + 1)?, clone(it, &x, seen, depth + 1)?);
                it.call(&add, &out, &[k, x])?;
            } else {
                let x = clone(it, &e, seen, depth + 1)?;
                it.call(&add, &out, &[x])?;
            }
        }
        return Ok(out);
    }
    let out = if is_array { it.new_array(Vec::new()) } else { it.new_object() };
    if let Some(ms @ Value::Num(_)) = own(v, "@@ms") {
        set_proto(&out, &proto.clone().map_or(Value::Null, Value::Obj));
        put(&out, "@@ms", ms);
    }
    seen.push((o.clone(), out.clone()));
    if let Some(items) = v.as_array() {
        it.set(&out, "length", num(items.len()))?;
    }
    for k in it.keys(v) {
        let x = it.get(v, &k)?;
        let x = clone(it, &x, seen, depth + 1)?;
        it.set(&out, &k, x)?;
    }
    Ok(out)
}

type Pairs = RefCell<Vec<(String, String)>>;

fn pairs(it: &mut Interp, v: &Value) -> R<Rc<Pairs>> {
    state::<Pairs>(it, v).map_or_else(|| type_error("incompatible receiver"), Ok)
}

fn unform(s: &str) -> String {
    let bytes = s.replace('+', " ");
    let mut rest = bytes.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        let hex = tail.get(..2).and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()).filter(|_| b == b'%') {
            Some(v) => {
                out.push(v);
                rest = tail.get(2..).unwrap_or_default();
            }
            None => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b' ' => "+".to_string(),
            b if b.is_ascii_alphanumeric() || b"*-._".contains(&b) => char::from(b).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn search_params(it: &mut Interp) {
    let ctor = |it: &mut Interp, this: &Value, a: &[Value]| {
        if !fresh(this) {
            return type_error("constructor requires 'new'");
        }
        let mut list = Vec::new();
        match arg(a, 0) {
            Value::Undefined => {}
            v @ Value::Obj(_) => {
                let entries = match v.as_array() {
                    Some(items) => items.into_iter().map(|e| Ok((it.get(&e, "0")?, it.get(&e, "1")?))).collect::<R<_>>()?,
                    None => {
                        let e = super::object::entries(it, &v)?;
                        e.into_iter().map(|(k, v)| (string(k), v)).collect::<Vec<_>>()
                    }
                };
                for (k, v) in entries {
                    list.push((it.to_str(&k)?, it.to_str(&v)?));
                }
            }
            v => {
                let s = it.to_str(&v)?;
                for part in s.strip_prefix('?').unwrap_or(&s).split('&').filter(|p| !p.is_empty()) {
                    let (k, v) = part.split_once('=').unwrap_or((part, ""));
                    list.push((unform(k), unform(v)));
                }
            }
        }
        attach(it, this, Rc::new(Pairs::new(list)));
        Ok(Value::Undefined)
    };
    let protos: &[(&str, Method)] = &[
        ("get", |it, t, a| {
            let k = it.to_str(&arg(a, 0))?;
            Ok(pairs(it, t)?.borrow().iter().find(|p| p.0 == k).map_or(Value::Null, |p| string(p.1.as_str())))
        }),
        ("getAll", |it, t, a| {
            let k = it.to_str(&arg(a, 0))?;
            let v = pairs(it, t)?.borrow().iter().filter(|p| p.0 == k).map(|p| string(p.1.as_str())).collect();
            Ok(it.new_array(v))
        }),
        ("has", |it, t, a| {
            let k = it.to_str(&arg(a, 0))?;
            Ok(Value::Bool(pairs(it, t)?.borrow().iter().any(|p| p.0 == k)))
        }),
        ("set", |it, t, a| {
            let (k, v) = (it.to_str(&arg(a, 0))?, it.to_str(&arg(a, 1))?);
            let list = pairs(it, t)?;
            let mut list = list.borrow_mut();
            let at = list.iter().position(|p| p.0 == k).unwrap_or(list.len());
            list.retain(|p| p.0 != k);
            let at = at.min(list.len());
            list.insert(at, (k, v));
            Ok(Value::Undefined)
        }),
        ("append", |it, t, a| {
            let (k, v) = (it.to_str(&arg(a, 0))?, it.to_str(&arg(a, 1))?);
            pairs(it, t)?.borrow_mut().push((k, v));
            Ok(Value::Undefined)
        }),
        ("delete", |it, t, a| {
            let k = it.to_str(&arg(a, 0))?;
            pairs(it, t)?.borrow_mut().retain(|p| p.0 != k);
            Ok(Value::Undefined)
        }),
        ("toString", |it, t, _| {
            let list = pairs(it, t)?;
            let v: Vec<String> = list.borrow().iter().map(|p| format!("{}={}", form(&p.0), form(&p.1))).collect();
            Ok(string(v.join("&")))
        }),
        ("forEach", |it, t, a| {
            let list = pairs(it, t)?.borrow().clone();
            for (k, v) in list {
                it.call(&arg(a, 0), &arg(a, 1), &[string(v), string(k), t.clone()])?;
            }
            Ok(Value::Undefined)
        }),
        ("entries", |it, t, _| {
            let list = pairs(it, t)?.borrow().clone();
            let v = list.into_iter().map(|(k, v)| it.new_array(vec![string(k), string(v)])).collect();
            Ok(iterator(v))
        }),
    ];
    let (_, p) = class(it, "URLSearchParams", ctor, protos, &[]);
    let entries = own(&p, "entries").unwrap_or_default();
    put(&p, "@@iterator", entries);
}

/// Typed arrays are plain arrays with a class prototype; element writes are not clamped or wrapped.
fn typed_arrays(it: &mut Interp) {
    type TypedArrayKind = (&'static str, u32, fn(f64) -> f64);
    let kinds: [TypedArrayKind; 9] = [
        ("Int8Array", 1, |n| f64::from(n as i64 as i8)),
        ("Uint8Array", 1, |n| f64::from(n as i64 as u8)),
        ("Uint8ClampedArray", 1, |n| f64::from(n.round_ties_even() as u8)),
        ("Int16Array", 2, |n| f64::from(n as i64 as i16)),
        ("Uint16Array", 2, |n| f64::from(n as i64 as u16)),
        ("Int32Array", 4, |n| f64::from(n as i64 as i32)),
        ("Uint32Array", 4, |n| f64::from(n as i64 as u32)),
        ("Float32Array", 4, |n| f64::from(n as f32)),
        ("Float64Array", 8, |n| n),
    ];
    for (name, size, coerce) in kinds {
        let proto = it.new_object();
        let p = proto.clone();
        let ctor = it.native(name, move |it, _, a| {
            let items = match arg(a, 0) {
                v @ Value::Obj(_) => {
                    let mut items = it.iterate(&v)?;
                    for x in &mut items {
                        *x = Value::Num(coerce(it.to_number(x)?));
                    }
                    items
                }
                v => {
                    let n = if v.is_nullish() { 0.0 } else { it.to_number(&v)? };
                    if !(0.0..=MAX_LEN as f64).contains(&n) {
                        return range_error("Invalid typed array length");
                    }
                    charge(it, n as usize)?;
                    vec![Value::Num(0.0); n as usize]
                }
            };
            let out = it.new_array(items);
            set_proto(&out, &p);
            Ok(out)
        });
        put(&proto, "BYTES_PER_ELEMENT", Value::Num(f64::from(size)));
        put(&proto, "constructor", ctor.clone());
        hide(&proto);
        put(&ctor, "prototype", proto);
        put(&ctor, "BYTES_PER_ELEMENT", Value::Num(f64::from(size)));
        it.set_global(name, ctor);
    }
}

pub(super) fn install(it: &mut Interp) {
    let w = it.window();
    let table: &[(&str, Method)] = &[
        ("atob", atob),
        ("btoa", btoa),
        ("structuredClone", |it, _, a| clone(it, &arg(a, 0), &mut Vec::new(), 0)),
    ];
    methods(it, &w, table);
    search_params(it);
    typed_arrays(it);
    let protos: &[(&str, Method)] = &[("encode", |it, _, a| {
        let s = if a.is_empty() { String::new() } else { it.to_str(&arg(a, 0))? };
        charge(it, s.len())?;
        let out = it.new_array(s.bytes().map(|b| Value::Num(f64::from(b))).collect());
        let ctor = it.global("Uint8Array");
        let proto = it.get(&ctor, "prototype")?;
        set_proto(&out, &proto);
        Ok(out)
    })];
    class(it, "TextEncoder", |_, _, _| Ok(Value::Undefined), protos, &[]);
}
