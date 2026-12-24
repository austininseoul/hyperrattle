//! `Promise` over the interpreter job queue.
use super::*;

#[derive(Default)]
struct Promise {
    /// `Some((fulfilled, value))` once settled.
    result: RefCell<Option<(bool, Value)>>,
    waiting: RefCell<Vec<Reaction>>,
    /// Set by the first `resolve` / `reject` call, which may precede settlement when adopting a thenable.
    locked: Cell<bool>,
}

type Reaction = Rc<dyn Fn(&mut Interp, bool, Value)>;

fn settle(it: &mut Interp, p: &Rc<Promise>, ok: bool, v: Value) {
    if p.result.borrow().is_some() {
        return;
    }
    *p.result.borrow_mut() = Some((ok, v.clone()));
    for r in p.waiting.take() {
        schedule(it, r, ok, v.clone());
    }
}

fn schedule(it: &mut Interp, r: Reaction, ok: bool, v: Value) {
    let job = it.native("", move |it, _, _| {
        r(it, ok, v.clone());
        Ok(Value::Undefined)
    });
    it.queue_job(job, Vec::new());
}

fn subscribe(it: &mut Interp, p: &Rc<Promise>, r: Reaction) {
    let done = p.result.borrow().clone();
    match done {
        Some((ok, v)) => schedule(it, r, ok, v),
        None => p.waiting.borrow_mut().push(r),
    }
}

/// The resolution procedure (adopts thenables).
fn resolve(it: &mut Interp, p: &Rc<Promise>, v: Value) {
    if is_object(&v) {
        match it.get(&v, "then") {
            Err(e) => {
                let e = it.error_value(&e);
                return settle(it, p, false, e);
            }
            Ok(then) if then.is_function() => {
                if state::<Promise>(it, &v).is_some_and(|q| Rc::ptr_eq(&q, p)) {
                    let e = it.error_value(&JsError::new("TypeError: Chaining cycle detected for promise"));
                    return settle(it, p, false, e);
                }
                let (res, rej) = resolvers(it, p);
                let job = it.native("", move |it, _, _| {
                    if let Err(e) = it.call(&then, &v, &[res.clone(), rej.clone()]) {
                        let e = it.error_value(&e);
                        it.call(&rej, &Value::Undefined, &[e])?;
                    }
                    Ok(Value::Undefined)
                });
                return it.queue_job(job, Vec::new());
            }
            Ok(_) => {}
        }
    }
    settle(it, p, true, v);
}

/// One-shot `(resolve, reject)` pair.
fn resolvers(it: &mut Interp, p: &Rc<Promise>) -> (Value, Value) {
    let used = Rc::new(Cell::new(false));
    let (q, u) = (p.clone(), used.clone());
    let res = it.native("resolve", move |it, _, a| {
        if !u.replace(true) {
            resolve(it, &q, arg(a, 0));
        }
        Ok(Value::Undefined)
    });
    let q = p.clone();
    let rej = it.native("reject", move |it, _, a| {
        if !used.replace(true) {
            settle(it, &q, false, arg(a, 0));
        }
        Ok(Value::Undefined)
    });
    (res, rej)
}

fn pending(it: &mut Interp) -> (Value, Rc<Promise>) {
    let ctor = it.global("Promise");
    let out = it.new_object();
    if let Ok(proto) = it.get(&ctor, "prototype") {
        set_proto(&out, &proto);
    }
    let p = Rc::new(Promise::default());
    p.locked.set(true);
    attach(it, &out, p.clone());
    (out, p)
}

fn resolved(it: &mut Interp, v: Value) -> (Value, Rc<Promise>) {
    if let Some(p) = state::<Promise>(it, &v) {
        return (v, p);
    }
    let (out, p) = pending(it);
    resolve(it, &p, v);
    (out, p)
}

fn then(it: &mut Interp, this: &Value, ok: Value, fail: Value) -> R {
    let Some(p) = state::<Promise>(it, this) else { return type_error("then called on a non-promise") };
    let (out, next) = pending(it);
    let reaction: Reaction = Rc::new(move |it, fulfilled, v| {
        let f = if fulfilled { &ok } else { &fail };
        if !f.is_function() {
            return settle(it, &next, fulfilled, v);
        }
        match it.call(f, &Value::Undefined, &[v]) {
            Ok(r) => resolve(it, &next, r),
            Err(e) => {
                let e = it.error_value(&e);
                settle(it, &next, false, e);
            }
        }
    });
    subscribe(it, &p, reaction);
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Combine {
    All,
    AllSettled,
    Any,
    Race,
}

fn combine(it: &mut Interp, list: &Value, mode: Combine) -> R {
    let items = it.iterate(list)?;
    let (out, p) = pending(it);
    let left = Rc::new(Cell::new(items.len()));
    let slots = Rc::new(RefCell::new(vec![Value::Undefined; items.len()]));
    let finish = move |it: &mut Interp, p: &Rc<Promise>, all: Vec<Value>| {
        let list = it.new_array(all);
        if mode == Combine::Any {
            let e = it.global("AggregateError");
            let e = it.construct(&e, &[list, Value::str("All promises were rejected")]).unwrap_or_default();
            settle(it, p, false, e);
        } else {
            settle(it, p, true, list);
        }
    };
    if items.is_empty() && mode != Combine::Race {
        finish(it, &p, Vec::new());
    }
    for (i, item) in items.into_iter().enumerate() {
        let (_, q) = resolved(it, item);
        let (p, left, slots) = (p.clone(), left.clone(), slots.clone());
        let reaction: Reaction = Rc::new(move |it, ok, v| {
            let v = match mode {
                Combine::Race => return settle(it, &p, ok, v),
                Combine::All if !ok => return settle(it, &p, false, v),
                Combine::Any if ok => return settle(it, &p, true, v),
                Combine::All | Combine::Any => v,
                Combine::AllSettled => {
                    let r = it.new_object();
                    put(&r, "status", Value::str(if ok { "fulfilled" } else { "rejected" }));
                    put(&r, if ok { "value" } else { "reason" }, v);
                    r
                }
            };
            if let Some(s) = slots.borrow_mut().get_mut(i) {
                *s = v;
            }
            left.set(left.get().saturating_sub(1));
            if left.get() == 0 {
                let all = slots.borrow().clone();
                finish(it, &p, all);
            }
        });
        subscribe(it, &q, reaction);
    }
    Ok(out)
}

pub(super) fn install(it: &mut Interp) {
    let ctor = |it: &mut Interp, this: &Value, a: &[Value]| {
        if !fresh(this) {
            return type_error("Promise constructor cannot be invoked without 'new'");
        }
        let f = callback(a)?;
        let p = Rc::new(Promise::default());
        attach(it, this, p.clone());
        let (res, rej) = resolvers(it, &p);
        if let Err(e) = it.call(&f, &Value::Undefined, &[res, rej.clone()]) {
            let e = it.error_value(&e);
            it.call(&rej, &Value::Undefined, &[e])?;
        }
        Ok(Value::Undefined)
    };
    let protos: &[(&str, Method)] = &[
        ("then", |it, this, a| then(it, this, arg(a, 0), arg(a, 1))),
        ("catch", |it, this, a| then(it, this, Value::Undefined, arg(a, 0))),
        ("finally", |it, this, a| {
            let f = arg(a, 0);
            if !f.is_function() {
                return then(it, this, f.clone(), f);
            }
            let g = f.clone();
            let ok = it.native("", move |it, _, a| {
                let v = arg(a, 0);
                let r = it.call(&f, &Value::Undefined, &[])?;
                let (r, _) = resolved(it, r);
                let back = it.native("", move |_, _, _| Ok(v.clone()));
                then(it, &r, back, Value::Undefined)
            });
            let fail = it.native("", move |it, _, a| {
                let v = arg(a, 0);
                let r = it.call(&g, &Value::Undefined, &[])?;
                let (r, _) = resolved(it, r);
                let back = it.native("", move |_, _, _| {
                    Err(JsError { message: v.to_js_string(), value: Some(v.clone()) })
                });
                then(it, &r, back, Value::Undefined)
            });
            then(it, this, ok, fail)
        }),
    ];
    let statics: &[(&str, Method)] = &[
        ("resolve", |it, _, a| Ok(resolved(it, arg(a, 0)).0)),
        ("reject", |it, _, a| {
            let (out, p) = pending(it);
            settle(it, &p, false, arg(a, 0));
            Ok(out)
        }),
        ("all", |it, _, a| combine(it, &arg(a, 0), Combine::All)),
        ("allSettled", |it, _, a| combine(it, &arg(a, 0), Combine::AllSettled)),
        ("any", |it, _, a| combine(it, &arg(a, 0), Combine::Any)),
        ("race", |it, _, a| combine(it, &arg(a, 0), Combine::Race)),
    ];
    class(it, "Promise", ctor, protos, statics);
}
