//! Object, Function, Symbol, Boolean, Reflect and Error classes.
use super::*;

pub(super) fn install(it: &mut Interp) {
    let statics: &[(&str, Method)] = &[
        ("keys", |it, _, a| {
            let keys = own_keys(it, &arg(a, 0))?;
            Ok(it.new_array(keys.into_iter().map(string).collect()))
        }),
        ("values", |it, _, a| {
            let items = entries(it, &arg(a, 0))?.into_iter().map(|e| e.1).collect();
            Ok(it.new_array(items))
        }),
        ("entries", |it, _, a| {
            let items = entries(it, &arg(a, 0))?;
            let pairs = items.into_iter().map(|(k, v)| it.new_array(vec![string(k), v])).collect();
            Ok(it.new_array(pairs))
        }),
        ("assign", |it, _, a| {
            let target = arg(a, 0);
            for src in a.iter().skip(1).filter(|v| !v.is_nullish()) {
                for (k, v) in entries(it, src)? {
                    it.set(&target, &k, v)?;
                }
            }
            Ok(target)
        }),
        ("freeze", |_, _, a| {
            if let Some(Value::Obj(o)) = a.first() {
                o.borrow_mut().meta.frozen = true;
            }
            Ok(arg(a, 0))
        }),
        ("isFrozen", |_, _, a| Ok(Value::Bool(!matches!(a.first(), Some(Value::Obj(o)) if !o.borrow().meta.frozen)))),
        ("seal", |_, _, a| Ok(arg(a, 0))),
        ("isSealed", |_, _, a| Ok(Value::Bool(!matches!(a.first(), Some(Value::Obj(o)) if !o.borrow().meta.frozen)))),
        ("preventExtensions", |_, _, a| Ok(arg(a, 0))),
        ("isExtensible", |_, _, a| Ok(Value::Bool(matches!(a.first(), Some(Value::Obj(o)) if !o.borrow().meta.frozen)))),
        ("fromEntries", |it, _, a| {
            let out = it.new_object();
            for e in it.iterate(&arg(a, 0))? {
                let (k, v) = (it.get(&e, "0")?, it.get(&e, "1")?);
                let k = it.to_str(&k)?;
                it.set(&out, &k, v)?;
            }
            Ok(out)
        }),
        ("groupBy", |it, _, a| {
            let f = arg(a, 1);
            let out = it.new_object();
            for (i, v) in it.iterate(&arg(a, 0))?.into_iter().enumerate() {
                let k = it.call(&f, &Value::Undefined, &[v.clone(), num(i)])?;
                let k = it.to_str(&k)?;
                match own(&out, &k) {
                    Some(Value::Obj(g)) => {
                        if let ObjectKind::Array(items) = &mut g.borrow_mut().kind {
                            items.push(v);
                        }
                    }
                    _ => {
                        let g = it.new_array(vec![v]);
                        put(&out, &k, g);
                    }
                }
            }
            Ok(out)
        }),
        ("create", |it, _, a| {
            let out = it.new_object();
            set_proto(&out, &arg(a, 0));
            define_all(it, &out, &arg(a, 1))?;
            Ok(out)
        }),
        ("defineProperty", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            define(it, &arg(a, 0), &k, &arg(a, 2))?;
            Ok(arg(a, 0))
        }),
        ("defineProperties", |it, _, a| {
            define_all(it, &arg(a, 0), &arg(a, 1))?;
            Ok(arg(a, 0))
        }),
        ("getPrototypeOf", |it, _, a| Ok(proto_of(it, &arg(a, 0)))),
        ("setPrototypeOf", |_, _, a| set_proto_checked(a).map(|()| arg(a, 0))),
        ("getOwnPropertyNames", |it, _, a| {
            let names = own_names(&arg(a, 0));
            Ok(it.new_array(names.into_iter().filter(|k| !k.starts_with("@@")).map(string).collect()))
        }),
        ("getOwnPropertySymbols", |it, _, a| {
            let names = own_names(&arg(a, 0));
            let symbol = |k: &String| k.starts_with("@@") && !k.starts_with("@@#") && !INTERNAL.contains(&k.as_str());
            Ok(it.new_array(names.into_iter().filter(symbol).map(string).collect()))
        }),
        ("getOwnPropertyDescriptor", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            descriptor(it, &arg(a, 0), &k)
        }),
        ("getOwnPropertyDescriptors", |it, _, a| {
            let out = it.new_object();
            for k in own_names(&arg(a, 0)) {
                let d = descriptor(it, &arg(a, 0), &k)?;
                put(&out, &k, d);
            }
            Ok(out)
        }),
        ("is", |_, _, a| {
            Ok(Value::Bool(match (arg(a, 0), arg(a, 1)) {
                (Value::Num(x), Value::Num(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
                (x, y) => x.strict_eq(&y),
            }))
        }),
        ("hasOwn", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            Ok(Value::Bool(has_own(&arg(a, 0), &k)))
        }),
    ];
    let protos: &[(&str, Method)] = &[
        ("hasOwnProperty", |it, this, a| {
            let k = it.to_str(&arg(a, 0))?;
            Ok(Value::Bool(has_own(this, &k)))
        }),
        ("propertyIsEnumerable", |it, this, a| {
            let k = it.to_str(&arg(a, 0))?;
            Ok(Value::Bool(it.keys(this).contains(&k)))
        }),
        ("isPrototypeOf", |_, this, a| {
            let Value::Obj(p) = this else { return Ok(Value::Bool(false)) };
            let mut cur = a.first().and_then(|v| Interp::object_ref(v)?.borrow().proto.clone());
            while let Some(c) = cur {
                if Rc::ptr_eq(&c, p) {
                    return Ok(Value::Bool(true));
                }
                cur = c.borrow().proto.clone();
            }
            Ok(Value::Bool(false))
        }),
        ("toString", |it, this, _| {
            let tag = match this {
                Value::Undefined => "Undefined".to_string(),
                Value::Null => "Null".into(),
                Value::Str(_) => "String".into(),
                Value::Num(_) => "Number".into(),
                Value::Bool(_) => "Boolean".into(),
                Value::Obj(_) => match it.get(this, "@@toStringTag")? {
                    Value::Str(s) => s.to_string(),
                    _ if this.is_function() => "Function".into(),
                    _ if this.as_array().is_some() => "Array".into(),
                    _ => "Object".into(),
                },
            };
            Ok(string(format!("[object {tag}]")))
        }),
        ("toLocaleString", |it, this, _| it.to_str(this).map(string)),
        ("valueOf", |_, this, _| Ok(this.clone())),
    ];
    let ctor = |it: &mut Interp, this: &Value, a: &[Value]| {
        Ok(match arg(a, 0) {
            v @ Value::Obj(_) => v,
            _ if fresh(this) => Value::Undefined,
            _ => it.new_object(),
        })
    };
    let (_, p) = class(it, "Object", ctor, protos, statics);
    it.set_global("@@object", p);

    let protos: &[(&str, Method)] = &[
        ("call", |it, this, a| it.call(this, &arg(a, 0), a.get(1..).unwrap_or_default())),
        ("apply", |it, this, a| {
            let list = if arg(a, 1).is_nullish() { Vec::new() } else { it.iterate(&arg(a, 1))? };
            it.call(this, &arg(a, 0), &list)
        }),
        ("bind", bind),
        ("toString", |_, this, _| Ok(string(this.to_js_string()))),
    ];
    let (_, p) = class(it, "Function", |_, _, _| type_error("Function constructor is not supported"), protos, &[]);
    it.set_global("@@function", p);

    let boolean = |_: &mut Interp, this: &Value, a: &[Value]| {
        let v = Value::Bool(arg(a, 0).truthy());
        if fresh(this) {
            put(this, "@@prim", v.clone());
        }
        Ok(v)
    };
    let protos: &[(&str, Method)] = &[
        ("toString", |_, this, _| Ok(string(own(this, "@@prim").unwrap_or_else(|| this.clone()).to_js_string()))),
        ("valueOf", |_, this, _| Ok(own(this, "@@prim").unwrap_or_else(|| this.clone()))),
    ];
    let (_, p) = class(it, "Boolean", boolean, protos, &[]);
    it.set_global("@@boolean", p);

    symbols(it);
    errors(it);
    reflect(it);
}

const INTERNAL: [&str; 4] = ["@@data", "@@prim", "@@ms", "@@hostClass"];

pub(super) fn proto_of(it: &Interp, v: &Value) -> Value {
    let slot = match v {
        Value::Undefined | Value::Null => return Value::Null,
        Value::Str(_) => "@@string",
        Value::Num(_) => "@@number",
        Value::Bool(_) => "@@boolean",
        Value::Obj(o) => {
            let b = o.borrow();
            if let Some(p) = &b.proto {
                return Value::Obj(p.clone());
            }
            match &b.kind {
                ObjectKind::Array(_) => "@@array",
                ObjectKind::Native(_) | ObjectKind::Function(_) => "@@function",
                _ => "@@object",
            }
        }
    };
    let p = intrinsic(it, slot);
    if p.strict_eq(v) { Value::Null } else { p }
}

fn set_proto_checked(a: &[Value]) -> R<()> {
    let (target, proto) = (arg(a, 0), arg(a, 1));
    let mut cur = Interp::object_ref(&proto);
    while let Some(c) = cur {
        if target.strict_eq(&Value::Obj(c.clone())) {
            return type_error("Cyclic __proto__ value");
        }
        cur = c.borrow().proto.clone();
    }
    set_proto(&target, &proto);
    Ok(())
}

fn own_keys(it: &mut Interp, v: &Value) -> R<Vec<String>> {
    if v.is_nullish() {
        return type_error("Cannot convert undefined or null to object");
    }
    let keys = it.keys(v);
    charge(it, keys.len())?;
    Ok(keys)
}

pub(super) fn entries(it: &mut Interp, v: &Value) -> R<Vec<(String, Value)>> {
    let keys = own_keys(it, v)?;
    keys.into_iter().map(|k| it.get(v, &k).map(|x| (k, x))).collect()
}

fn own_names(v: &Value) -> Vec<String> {
    let Value::Obj(o) = v else { return Vec::new() };
    let o = o.borrow();
    let mut out: Vec<String> = Vec::new();
    if let ObjectKind::Array(a) = &o.kind {
        out.extend((0..a.len()).map(|i| i.to_string()));
        out.push("length".into());
    }
    out.extend(o.props.iter().map(|p| p.0.to_string()));
    out
}

pub(super) fn has_own(v: &Value, key: &str) -> bool {
    let index = key.parse::<usize>().ok().filter(|i| i.to_string() == key);
    match v {
        Value::Str(s) => key == "length" || index.is_some_and(|i| i < s.chars().count()),
        Value::Obj(o) => {
            let o = o.borrow();
            let element = match &o.kind {
                ObjectKind::Array(a) => key == "length" || index.is_some_and(|i| i < a.len()),
                _ => false,
            };
            element || o.own(key).is_some()
        }
        _ => false,
    }
}

fn define(it: &mut Interp, target: &Value, key: &str, desc: &Value) -> R<()> {
    let Value::Obj(o) = target else { return type_error("Object.defineProperty called on non-object") };
    if !is_object(desc) {
        return type_error("Property description must be an object");
    }
    if o.borrow().meta.frozen {
        return type_error(format!("Cannot define property {key}, object is not extensible"));
    }
    let (g, s) = (it.get(desc, "get")?, it.get(desc, "set")?);
    if g.is_function() || s.is_function() {
        it.define_accessor(target, key, g.is_function().then_some(g), s.is_function().then_some(s));
        return Ok(());
    }
    if !it.has(desc, "value")? && has_own(target, key) {
        return Ok(());
    }
    let v = it.get(desc, "value")?;
    if matches!(o.borrow().kind, ObjectKind::Array(_)) {
        return it.set(target, key, v);
    }
    put(target, key, v);
    Ok(())
}

fn define_all(it: &mut Interp, target: &Value, props: &Value) -> R<()> {
    if props.is_nullish() {
        return Ok(());
    }
    for (k, d) in entries(it, props)? {
        define(it, target, &k, &d)?;
    }
    Ok(())
}

fn descriptor(it: &mut Interp, target: &Value, key: &str) -> R {
    if !has_own(target, key) {
        return Ok(Value::Undefined);
    }
    let out = it.new_object();
    let accessor = match own(target, key) {
        Some(Value::Obj(s)) => match &s.borrow().kind {
            ObjectKind::Accessor { get, set } => Some((get.clone(), set.clone())),
            _ => None,
        },
        _ => None,
    };
    if let Some((g, s)) = accessor {
        put(&out, "get", g.unwrap_or_default());
        put(&out, "set", s.unwrap_or_default());
    } else {
        let v = it.get(target, key)?;
        put(&out, "value", v);
        let frozen = matches!(target, Value::Obj(o) if o.borrow().meta.frozen);
        put(&out, "writable", Value::Bool(!frozen));
    }
    let listed = it.keys(target).iter().any(|k| k == key);
    put(&out, "enumerable", Value::Bool(listed));
    put(&out, "configurable", Value::Bool(true));
    Ok(out)
}

fn bind(it: &mut Interp, this: &Value, a: &[Value]) -> R {
    if !this.is_function() {
        return type_error("Bind must be called on a function");
    }
    let (f, bound, head) = (this.clone(), arg(a, 0), a.get(1..).unwrap_or_default().to_vec());
    let name = it.get(this, "name")?.to_js_string();
    let proto = it.get(this, "prototype")?;
    let p = Interp::object_ref(&proto);
    let out = it.native(&format!("bound {name}"), move |it, this, rest| {
        let mut args = head.clone();
        args.extend_from_slice(rest);
        let constructing = fresh(this)
            && matches!((this, &p), (Value::Obj(o), Some(p)) if o.borrow().proto.as_ref().is_some_and(|q| Rc::ptr_eq(p, q)));
        if constructing { it.construct(&f, &args) } else { it.call(&f, &bound, &args) }
    });
    if is_object(&proto) {
        put(&out, "prototype", proto);
    }
    Ok(out)
}

fn symbols(it: &mut Interp) {
    let next = Cell::new(0_u32);
    let ctor = move |it: &mut Interp, _: &Value, a: &[Value]| {
        let d = if a.is_empty() { String::new() } else { it.to_str(&arg(a, 0))? };
        Ok(string(format!("@@sym:{}:{d}", next.replace(next.get().wrapping_add(1)))))
    };
    let protos: &[(&str, Method)] = &[
        ("toString", |_, this, _| Ok(string(format!("Symbol({})", symbol_name(this).unwrap_or_default())))),
        ("valueOf", |_, this, _| Ok(this.clone())),
    ];
    let statics: &[(&str, Method)] = &[
        ("for", |it, _, a| Ok(string(format!("@@for:{}", it.to_str(&arg(a, 0))?)))),
        ("keyFor", |_, _, a| {
            Ok(match a.first() {
                Some(Value::Str(s)) => s.strip_prefix("@@for:").map_or(Value::Undefined, Value::str),
                _ => Value::Undefined,
            })
        }),
    ];
    let (c, p) = class(it, "Symbol", ctor, protos, statics);
    for name in ["iterator", "asyncIterator", "hasInstance", "toPrimitive", "toStringTag", "species"] {
        put(&c, name, string(format!("@@{name}")));
    }
    it.set_global("@@symbol", p);
}

fn errors(it: &mut Interp) {
    let mut base: Option<(Value, Value)> = None;
    let names =
        ["Error", "TypeError", "RangeError", "SyntaxError", "ReferenceError", "URIError", "EvalError", "AggregateError"];
    for name in names {
        let init = move |it: &mut Interp, this: &Value, a: &[Value]| {
            if !fresh(this) {
                let c = it.global(name);
                return it.construct(&c, a);
            }
            let a = if name == "AggregateError" {
                let list = if a.is_empty() { Vec::new() } else { it.iterate(&arg(a, 0))? };
                let list = it.new_array(list);
                put(this, "errors", list);
                a.get(1..).unwrap_or_default()
            } else {
                a
            };
            if !matches!(a.first(), None | Some(Value::Undefined)) {
                let m = it.to_str(&arg(a, 0))?;
                put(this, "message", string(m));
            }
            if let Some(o @ Value::Obj(_)) = a.get(1)
                && it.has(o, "cause")?
            {
                let cause = it.get(o, "cause")?;
                put(this, "cause", cause);
            }
            Ok(Value::Undefined)
        };
        let (c, p) = class(it, name, init, &[], &[]);
        put(&p, "name", Value::str(name));
        put(&p, "message", Value::str(""));
        if let Some((bc, bp)) = &base {
            set_proto(&c, bc);
            set_proto(&p, bp);
            continue;
        }
        let shared: &[(&str, Method)] = &[("toString", |it, this, _| describe(it, this).map(string))];
        methods(it, &p, shared);
        let get = it.native("stack", |it, this, _| Ok(string(describe(it, this)? + "\n    at <anonymous>")));
        let set = it.native("stack", |_, this, a| {
            put(this, "stack", arg(a, 0));
            Ok(Value::Undefined)
        });
        it.define_accessor(&p, "stack", Some(get), Some(set));
        put(&p, "@@toStringTag", Value::str("Error"));
        let capture: &[(&str, Method)] = &[("captureStackTrace", |_, _, _| Ok(Value::Undefined))];
        methods(it, &c, capture);
        base = Some((c, p));
    }
}

fn describe(it: &mut Interp, e: &Value) -> R<String> {
    let (name, message) = (it.get(e, "name")?, it.get(e, "message")?);
    let name = if name.is_nullish() { "Error".to_string() } else { it.to_str(&name)? };
    let message = if message.is_nullish() { String::new() } else { it.to_str(&message)? };
    Ok(match (name.is_empty(), message.is_empty()) {
        (_, true) => name,
        (true, _) => message,
        _ => format!("{name}: {message}"),
    })
}

fn reflect(it: &mut Interp) {
    let table: &[(&str, Method)] = &[
        ("ownKeys", |it, _, a| {
            let names = own_names(&arg(a, 0));
            Ok(it.new_array(names.into_iter().filter(|k| !INTERNAL.contains(&k.as_str())).map(string).collect()))
        }),
        ("get", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            it.get(&arg(a, 0), &k)
        }),
        ("set", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            it.set(&arg(a, 0), &k, arg(a, 2)).map(|()| Value::Bool(true))
        }),
        ("has", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            it.has(&arg(a, 0), &k).map(Value::Bool)
        }),
        ("apply", |it, _, a| {
            let list = it.iterate(&arg(a, 2))?;
            it.call(&arg(a, 0), &arg(a, 1), &list)
        }),
        ("construct", |it, _, a| {
            let list = it.iterate(&arg(a, 1))?;
            it.construct(&arg(a, 0), &list)
        }),
        ("getPrototypeOf", |it, _, a| Ok(proto_of(it, &arg(a, 0)))),
        ("setPrototypeOf", |_, _, a| Ok(Value::Bool(set_proto_checked(a).is_ok()))),
        ("defineProperty", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            Ok(Value::Bool(define(it, &arg(a, 0), &k, &arg(a, 2)).is_ok()))
        }),
        ("deleteProperty", |it, _, a| {
            let k = it.to_str(&arg(a, 1))?;
            if let Value::Obj(o) = arg(a, 0) {
                let mut o = o.borrow_mut();
                if o.meta.frozen {
                    return Ok(Value::Bool(false));
                }
                o.remove(&k);
            }
            Ok(Value::Bool(true))
        }),
    ];
    let r = it.new_object();
    methods(it, &r, table);
    hide(&r);
    it.set_global("Reflect", r);
}
