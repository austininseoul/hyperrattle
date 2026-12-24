//! Map and Set (linear lookup).
use super::*;

type Table = RefCell<Vec<(Value, Value)>>;

fn table(it: &mut Interp, v: &Value) -> R<Rc<Table>> {
    state::<Table>(it, v).map_or_else(|| type_error("incompatible receiver"), Ok)
}

fn store(it: &mut Interp, t: &Value, k: Value, v: Value) -> R {
    let tab = table(it, t)?;
    let mut tab = tab.borrow_mut();
    match tab.iter_mut().find(|e| e.0.strict_eq(&k)) {
        Some(e) => e.1 = v,
        None => tab.push((k, v)),
    }
    Ok(t.clone())
}

pub(super) fn install(it: &mut Interp) {
    let protos: &[(&str, Method)] = &[
        ("get", |it, t, a| Ok(table(it, t)?.borrow().iter().find(|e| e.0.strict_eq(&arg(a, 0))).map(|e| e.1.clone()).unwrap_or_default())),
        ("has", |it, t, a| Ok(Value::Bool(table(it, t)?.borrow().iter().any(|e| e.0.strict_eq(&arg(a, 0)))))),
        ("set", |it, t, a| store(it, t, arg(a, 0), arg(a, 1))),
        ("add", |it, t, a| store(it, t, arg(a, 0), arg(a, 0))),
        ("delete", |it, t, a| {
            let tab = table(it, t)?;
            let n = tab.borrow().len();
            tab.borrow_mut().retain(|e| !e.0.strict_eq(&arg(a, 0)));
            Ok(Value::Bool(tab.borrow().len() < n))
        }),
        ("clear", |it, t, _| { table(it, t)?.borrow_mut().clear(); Ok(Value::Undefined) }),
        ("forEach", |it, t, a| {
            let items = table(it, t)?.borrow().clone();
            for (k, v) in items { it.call(&arg(a, 0), &arg(a, 1), &[v, k, t.clone()])?; }
            Ok(Value::Undefined)
        }),
        ("keys", |it, t, _| Ok(iterator(table(it, t)?.borrow().iter().map(|e| e.0.clone()).collect()))),
        ("values", |it, t, _| Ok(iterator(table(it, t)?.borrow().iter().map(|e| e.1.clone()).collect()))),
        ("entries", |it, t, _| { let tab = table(it, t)?; let v = tab.borrow().iter().map(|e| it.new_array(vec![e.0.clone(), e.1.clone()])).collect(); Ok(iterator(v)) }),
    ];
    for (name, map) in [("Map", true), ("WeakMap", true), ("Set", false), ("WeakSet", false)] {
        let (_, p) = class(it, name, move |it, this, a| {
            if !fresh(this) { return type_error("constructor requires 'new'"); }
            attach(it, this, Rc::new(Table::default()));
            if !arg(a, 0).is_nullish() {
                for e in it.iterate(&arg(a, 0))? {
                    let (k, v) = if map { (it.get(&e, "0")?, it.get(&e, "1")?) } else { (e.clone(), e) };
                    store(it, this, k, v)?;
                }
            }
            Ok(Value::Undefined)
        }, protos, &[]);
        let f = own(&p, if map { "entries" } else { "values" }).unwrap_or_default();
        put(&p, "@@iterator", f);
        let size = it.native("size", |it, t, _| Ok(num(table(it, t)?.borrow().len())));
        it.define_accessor(&p, "size", Some(size), None);
    }
}
