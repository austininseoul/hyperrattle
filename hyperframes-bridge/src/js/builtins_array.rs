//! Array and typed arrays (typed arrays are arrays whose elements are coerced on construction).
use super::*;

pub(super) fn install(it: &mut Interp) {
    let statics: &[(&str, Method)] = &[
        ("isArray", |_, _, a| {
            let Some(Value::Obj(o)) = a.first() else { return Ok(Value::Bool(false)) };
            let o = o.borrow();
            let typed = o.proto.as_ref().is_some_and(|p| p.borrow().own("BYTES_PER_ELEMENT").is_some());
            Ok(Value::Bool(matches!(o.kind, ObjectKind::Array(_)) && !typed))
        }),
        ("of", |it, _, a| Ok(it.new_array(a.to_vec()))),
        ("from", |it, _, a| {
            let items = from(it, a)?;
            Ok(it.new_array(items))
        }),
    ];
    let ctor = |it: &mut Interp, _: &Value, a: &[Value]| {
        if let [Value::Num(n)] = a {
            let len = length(*n)?;
            charge(it, len)?;
            return Ok(it.new_array(vec![Value::Undefined; len]));
        }
        Ok(it.new_array(a.to_vec()))
    };
    let (_, p) = class(it, "Array", ctor, PROTO, statics);
    let values = own(&p, "values").unwrap_or_default();
    put(&p, "@@iterator", values);
    it.set_global("@@array", p.clone());
    typed(it, &p);
}

fn length(n: f64) -> R<usize> {
    if n >= 0.0 && n.fract() == 0.0 && n <= MAX_LEN as f64 { Ok(n as usize) } else { range_error("Invalid array length") }
}

/// Elements of any array-like receiver.
fn list(it: &mut Interp, this: &Value) -> R<Vec<Value>> {
    if this.is_nullish() {
        return type_error("Array.prototype method called on null or undefined");
    }
    let v = match own(this, "@@iterator") {
        None if is_object(this) && it.get(this, "length")?.is_nullish() && it.get(this, "@@iterator")?.is_nullish() => {
            Vec::new()
        }
        _ => it.iterate(this)?,
    };
    charge(it, v.len())?;
    Ok(v)
}

fn from(it: &mut Interp, a: &[Value]) -> R<Vec<Value>> {
    let mut items = list(it, &arg(a, 0))?;
    let (f, this) = (arg(a, 1), arg(a, 2));
    if !f.is_nullish() {
        for (i, v) in items.iter_mut().enumerate() {
            *v = it.call(&f, &this, &[std::mem::take(v), num(i)])?;
        }
    }
    Ok(items)
}

/// Runs `f` on the element storage; array-likes are copied out and written back.
fn mutate<T>(it: &mut Interp, this: &Value, f: impl FnOnce(&mut Vec<Value>) -> T) -> R<T> {
    if let Value::Obj(o) = this {
        let mut b = o.borrow_mut();
        let frozen = b.meta.frozen;
        if let ObjectKind::Array(a) = &mut b.kind {
            if frozen {
                return type_error("Cannot modify a frozen array");
            }
            return Ok(f(a));
        }
    }
    let mut items = list(it, this)?;
    let r = f(&mut items);
    let len = items.len();
    for (i, v) in items.into_iter().enumerate() {
        it.set(this, &i.to_string(), v)?;
    }
    it.set(this, "length", num(len))?;
    Ok(r)
}

fn len_of(it: &mut Interp, this: &Value) -> R<usize> {
    let n = it.get(this, "length")?.to_num();
    Ok(if n > 0.0 { n.min(MAX_LEN as f64) as usize } else { 0 })
}

/// Calls the callback argument per element until `step(item, index, result)` returns true.
fn walk(it: &mut Interp, this: &Value, a: &[Value], mut step: impl FnMut(Value, usize, Value) -> bool) -> R<()> {
    let (f, receiver) = (callback(a)?, arg(a, 1));
    for (i, v) in list(it, this)?.into_iter().enumerate() {
        let r = it.call(&f, &receiver, &[v.clone(), num(i), this.clone()])?;
        if step(v, i, r) {
            break;
        }
    }
    Ok(())
}

fn find_last(it: &mut Interp, this: &Value, a: &[Value]) -> R<Option<(usize, Value)>> {
    let (f, receiver) = (callback(a)?, arg(a, 1));
    for (i, v) in list(it, this)?.into_iter().enumerate().rev() {
        if it.call(&f, &receiver, &[v.clone(), num(i), this.clone()])?.truthy() {
            return Ok(Some((i, v)));
        }
    }
    Ok(None)
}

fn fold(it: &mut Interp, this: &Value, a: &[Value], right: bool) -> R {
    let f = callback(a)?;
    let mut items: Vec<(usize, Value)> = list(it, this)?.into_iter().enumerate().collect();
    if right {
        items.reverse();
    }
    let mut items = items.into_iter();
    let mut acc = match a.get(1) {
        Some(v) => v.clone(),
        None => match items.next() {
            Some((_, v)) => v,
            None => return type_error("Reduce of empty array with no initial value"),
        },
    };
    for (i, v) in items {
        acc = it.call(&f, &Value::Undefined, &[acc, v, num(i), this.clone()])?;
    }
    Ok(acc)
}

fn sorted(it: &mut Interp, items: Vec<Value>, cmp: &Value) -> R<Vec<Value>> {
    let total = items.len();
    let (mut src, undefined): (Vec<_>, Vec<_>) = items.into_iter().partition(|v| !matches!(v, Value::Undefined));
    if cmp.is_function() {
        // Hand-written merge sort: comparators may throw or be inconsistent, which std sorts do not tolerate.
        let n = src.len();
        let mut width = 1;
        while width < n {
            let mut out = Vec::with_capacity(total);
            for start in (0..n).step_by(width * 2) {
                let (mid, end) = ((start + width).min(n), (start + width * 2).min(n));
                let (mut i, mut j) = (start, mid);
                while i < mid && j < end {
                    let r = it.call(cmp, &Value::Undefined, &[src[i].clone(), src[j].clone()])?;
                    if it.to_number(&r)? > 0.0 {
                        out.push(src[j].clone());
                        j += 1;
                    } else {
                        out.push(src[i].clone());
                        i += 1;
                    }
                }
                out.extend_from_slice(&src[i..mid]);
                out.extend_from_slice(&src[j..end]);
            }
            src = out;
            width *= 2;
        }
    } else if !cmp.is_nullish() {
        return type_error("The comparison function must be either a function or undefined");
    } else {
        let mut keyed = Vec::with_capacity(total);
        for v in src {
            keyed.push((it.to_str(&v)?, v));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        src = keyed.into_iter().map(|k| k.1).collect();
    }
    src.extend(undefined);
    Ok(src)
}

fn flatten(items: Vec<Value>, depth: usize, budget: &mut usize, out: &mut Vec<Value>) -> R<()> {
    for v in items {
        if *budget == 0 {
            return range_error("Invalid array length");
        }
        *budget -= 1;
        match v.as_array() {
            Some(inner) if depth > 0 => flatten(inner, depth - 1, budget, out)?,
            _ => out.push(v),
        }
    }
    Ok(())
}

fn splice(it: &mut Interp, a: &[Value], items: &mut Vec<Value>) -> R<Vec<Value>> {
    let len = items.len();
    let start = rel_arg(it, a, 0, len, 0)?;
    let count = match a.len() {
        0 => 0,
        1 => len - start,
        _ => int_arg(it, a, 1, 0.0)?.clamp(0.0, (len - start) as f64) as usize,
    };
    Ok(items.splice(start..start + count, a.iter().skip(2).cloned()).collect())
}

fn same_zero(a: &Value, b: &Value) -> bool {
    a.strict_eq(b) || matches!((a, b), (Value::Num(x), Value::Num(y)) if x.is_nan() && y.is_nan())
}

/// Element search without copying real arrays.
fn position(it: &mut Interp, this: &Value, a: &[Value], eq: fn(&Value, &Value) -> bool) -> R<Option<usize>> {
    let len = len_of(it, this)?;
    let (from, needle) = (rel_arg(it, a, 1, len, 0)?, arg(a, 0));
    charge(it, len)?;
    let find = |items: &[Value]| items.iter().skip(from).position(|v| eq(v, &needle)).map(|i| i + from);
    if let Value::Obj(o) = this
        && let ObjectKind::Array(items) = &o.borrow().kind
    {
        return Ok(find(items));
    }
    Ok(find(&list(it, this)?))
}

fn index(i: Option<usize>) -> Value {
    i.map_or(Value::Num(-1.0), num)
}

fn join(it: &mut Interp, this: &Value, sep: &str) -> R {
    let mut out = String::new();
    for (i, v) in list(it, this)?.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        if !v.is_nullish() {
            out.push_str(&it.to_str(v)?);
        }
    }
    Ok(string(out))
}

const PROTO: &[(&str, Method)] = &[
    ("push", |it, this, a| mutate(it, this, |v| {
        v.extend_from_slice(a);
        num(v.len())
    })),
    ("pop", |it, this, _| mutate(it, this, |v| v.pop().unwrap_or_default())),
    ("shift", |it, this, _| mutate(it, this, |v| if v.is_empty() { Value::Undefined } else { v.remove(0) })),
    ("unshift", |it, this, a| mutate(it, this, |v| {
        v.splice(0..0, a.iter().cloned());
        num(v.len())
    })),
    ("reverse", |it, this, _| mutate(it, this, |v| v.reverse()).map(|()| this.clone())),
    ("splice", |it, this, a| {
        let mut items = list(it, this)?;
        let removed = splice(it, a, &mut items)?;
        mutate(it, this, |v| *v = items)?;
        Ok(it.new_array(removed))
    }),
    ("sort", |it, this, a| {
        let items = list(it, this)?;
        let items = sorted(it, items, &arg(a, 0))?;
        mutate(it, this, |v| *v = items)?;
        Ok(this.clone())
    }),
    ("fill", |it, this, a| {
        let len = len_of(it, this)?;
        let (s, e) = (rel_arg(it, a, 1, len, 0)?, rel_arg(it, a, 2, len, len)?);
        charge(it, len)?;
        mutate(it, this, |v| v.iter_mut().take(e).skip(s).for_each(|x| *x = arg(a, 0)))?;
        Ok(this.clone())
    }),
    ("copyWithin", |it, this, a| {
        let mut items = list(it, this)?;
        let len = items.len();
        let (to, s, e) = (rel_arg(it, a, 0, len, 0)?, rel_arg(it, a, 1, len, 0)?, rel_arg(it, a, 2, len, len)?);
        let moved = items.get(s..e).unwrap_or_default().to_vec();
        items.iter_mut().skip(to).zip(moved).for_each(|(slot, v)| *slot = v);
        mutate(it, this, |v| *v = items)?;
        Ok(this.clone())
    }),
    ("slice", |it, this, a| {
        let len = len_of(it, this)?;
        let (s, e) = (rel_arg(it, a, 0, len, 0)?, rel_arg(it, a, 1, len, len)?);
        let direct = match this {
            Value::Obj(o) => match &o.borrow().kind {
                ObjectKind::Array(v) => Some(v.get(s..e).unwrap_or_default().to_vec()),
                _ => None,
            },
            _ => None,
        };
        let out = match direct {
            Some(v) => v,
            None => list(it, this)?.get(s..e).unwrap_or_default().to_vec(),
        };
        charge(it, out.len())?;
        Ok(it.new_array(out))
    }),
    ("concat", |it, this, a| {
        let mut out = list(it, this)?;
        for v in a {
            match v.as_array() {
                Some(items) => out.extend(items),
                None => out.push(v.clone()),
            }
        }
        charge(it, out.len())?;
        Ok(it.new_array(out))
    }),
    ("join", |it, this, a| {
        let sep = if arg(a, 0).is_nullish() { ",".to_string() } else { it.to_str(&arg(a, 0))? };
        join(it, this, &sep)
    }),
    ("toString", |it, this, _| join(it, this, ",")),
    ("at", |it, this, a| {
        let n = int_arg(it, a, 0, 0.0)?;
        let i = if n < 0.0 { n + len_of(it, this)? as f64 } else { n };
        if i < 0.0 { Ok(Value::Undefined) } else { it.get(this, &(i as usize).to_string()) }
    }),
    ("indexOf", |it, this, a| position(it, this, a, Value::strict_eq).map(index)),
    ("includes", |it, this, a| position(it, this, a, same_zero).map(|p| Value::Bool(p.is_some()))),
    ("lastIndexOf", |it, this, a| {
        let items = list(it, this)?;
        let from = int_arg(it, a, 1, f64::INFINITY)?;
        let end = if from < 0.0 { items.len() as f64 + from + 1.0 } else { from + 1.0 };
        let needle = arg(a, 0);
        Ok(index(items.iter().take(end.max(0.0) as usize).rposition(|v| v.strict_eq(&needle))))
    }),
    ("forEach", |it, this, a| walk(it, this, a, |_, _, _| false).map(|()| Value::Undefined)),
    ("map", |it, this, a| {
        let mut out = Vec::new();
        walk(it, this, a, |_, _, r| {
            out.push(r);
            false
        })?;
        Ok(it.new_array(out))
    }),
    ("filter", |it, this, a| {
        let mut out = Vec::new();
        walk(it, this, a, |v, _, r| {
            if r.truthy() {
                out.push(v);
            }
            false
        })?;
        Ok(it.new_array(out))
    }),
    ("some", |it, this, a| {
        let mut hit = false;
        walk(it, this, a, |_, _, r| {
            hit = r.truthy();
            hit
        })?;
        Ok(Value::Bool(hit))
    }),
    ("every", |it, this, a| {
        let mut all = true;
        walk(it, this, a, |_, _, r| {
            all = r.truthy();
            !all
        })?;
        Ok(Value::Bool(all))
    }),
    ("find", |it, this, a| {
        let mut hit = Value::Undefined;
        walk(it, this, a, |v, _, r| {
            if r.truthy() {
                hit = v;
            }
            r.truthy()
        })?;
        Ok(hit)
    }),
    ("findIndex", |it, this, a| {
        let mut hit = None;
        walk(it, this, a, |_, i, r| {
            hit = r.truthy().then_some(i);
            r.truthy()
        })?;
        Ok(index(hit))
    }),
    ("findLast", |it, this, a| Ok(find_last(it, this, a)?.map(|h| h.1).unwrap_or_default())),
    ("findLastIndex", |it, this, a| Ok(index(find_last(it, this, a)?.map(|h| h.0)))),
    ("reduce", |it, this, a| fold(it, this, a, false)),
    ("reduceRight", |it, this, a| fold(it, this, a, true)),
    ("flat", |it, this, a| {
        let depth = int_arg(it, a, 0, 1.0)?.clamp(0.0, MAX_DEPTH as f64) as usize;
        let mut out = Vec::new();
        flatten(list(it, this)?, depth, &mut MAX_LEN.clone(), &mut out)?;
        charge(it, out.len())?;
        Ok(it.new_array(out))
    }),
    ("flatMap", |it, this, a| {
        let mut out = Vec::new();
        walk(it, this, a, |_, _, r| {
            match r.as_array() {
                Some(items) => out.extend(items),
                None => out.push(r),
            }
            false
        })?;
        Ok(it.new_array(out))
    }),
    ("keys", |it, this, _| Ok(iterator((0..len_of(it, this)?).map(num).collect()))),
    ("values", |it, this, _| {
        // `list` would recurse through `@@iterator` for array-likes borrowing this method.
        let n = len_of(it, this)?;
        let items = match this.as_array() {
            Some(items) => items,
            None => (0..n).map(|i| it.get(this, &i.to_string())).collect::<R<_>>()?,
        };
        charge(it, items.len())?;
        Ok(iterator(items))
    }),
    ("entries", |it, this, _| {
        let items = list(it, this)?;
        let pairs = items.into_iter().enumerate().map(|(i, v)| it.new_array(vec![num(i), v])).collect();
        Ok(iterator(pairs))
    }),
    ("toSorted", |it, this, a| {
        let items = list(it, this)?;
        let items = sorted(it, items, &arg(a, 0))?;
        Ok(it.new_array(items))
    }),
    ("toReversed", |it, this, _| {
        let mut items = list(it, this)?;
        items.reverse();
        Ok(it.new_array(items))
    }),
    ("toSpliced", |it, this, a| {
        let mut items = list(it, this)?;
        splice(it, a, &mut items)?;
        Ok(it.new_array(items))
    }),
    ("with", |it, this, a| {
        let mut items = list(it, this)?;
        let n = int_arg(it, a, 0, 0.0)?;
        let i = if n < 0.0 { n + items.len() as f64 } else { n };
        match items.get_mut(i as usize) {
            Some(slot) if i >= 0.0 => *slot = arg(a, 1),
            _ => return range_error("Invalid index"),
        }
        Ok(it.new_array(items))
    }),
];

type TypedArraySpec = (&'static str, f64, fn(f64) -> f64);

const TYPED: [TypedArraySpec; 9] = [
    ("Float32Array", 4.0, |n| f64::from(n as f32)),
    ("Float64Array", 8.0, |n| n),
    ("Int8Array", 1.0, |n| f64::from(wrap(n) as u8 as i8)),
    ("Uint8Array", 1.0, |n| f64::from(wrap(n) as u8)),
    ("Uint8ClampedArray", 1.0, |n| if n.is_nan() { 0.0 } else { n.clamp(0.0, 255.0).round_ties_even() }),
    ("Int16Array", 2.0, |n| f64::from(wrap(n) as u16 as i16)),
    ("Uint16Array", 2.0, |n| f64::from(wrap(n) as u16)),
    ("Int32Array", 4.0, |n| f64::from(wrap(n) as i32)),
    ("Uint32Array", 4.0, |n| f64::from(wrap(n))),
];

fn wrap(n: f64) -> u32 {
    if n.is_finite() { n.trunc().rem_euclid(4_294_967_296.0) as u32 } else { 0 }
}

fn typed(it: &mut Interp, array_proto: &Value) {
    let buffer = |it: &mut Interp, this: &Value, a: &[Value]| {
        let n = length(int_arg(it, a, 0, 0.0)?)?;
        put(this, "byteLength", num(n));
        Ok(Value::Undefined)
    };
    class(it, "ArrayBuffer", buffer, &[], &[]);
    for (name, bytes, coerce) in TYPED {
        let build = move |it: &mut Interp, items: Vec<Value>| -> R {
            let mut out = Vec::with_capacity(items.len());
            for v in &items {
                out.push(Value::Num(coerce(it.to_number(v)?)));
            }
            Ok(it.new_array(out))
        };
        let ctor = move |it: &mut Interp, _: &Value, a: &[Value]| {
            let source = arg(a, 0);
            let size = match own(&source, "byteLength") {
                Some(Value::Num(n)) => (n / bytes).floor(),
                _ if is_object(&source) => {
                    let items = list(it, &source)?;
                    return build(it, items);
                }
                _ => int_arg(it, a, 0, 0.0)?,
            };
            let len = length(size)?;
            charge(it, len)?;
            Ok(it.new_array(vec![Value::Num(0.0); len]))
        };
        let protos: &[(&str, Method)] = &[
            ("set", |it, this, a| {
                let (items, at) = (list(it, &arg(a, 0))?, int_arg(it, a, 1, 0.0)?.max(0.0) as usize);
                mutate(it, this, |v| v.iter_mut().skip(at).zip(items).for_each(|(slot, x)| *slot = x))?;
                Ok(Value::Undefined)
            }),
            ("subarray", |it, this, a| {
                let f = it.get(this, "slice")?;
                it.call(&f, this, a)
            }),
        ];
        let (c, p) = class(it, name, ctor, protos, &[]);
        set_proto(&p, array_proto);
        put(&c, "BYTES_PER_ELEMENT", Value::Num(bytes));
        put(&p, "BYTES_PER_ELEMENT", Value::Num(bytes));
        for (method, of) in [("from", false), ("of", true)] {
            let f = it.native(method, move |it, _, a| {
                let items = if of { a.to_vec() } else { from(it, a)? };
                let v = build(it, items)?;
                let c = it.global(name);
                let p = it.get(&c, "prototype")?;
                set_proto(&v, &p);
                Ok(v)
            });
            put(&c, method, f);
        }
    }
}
