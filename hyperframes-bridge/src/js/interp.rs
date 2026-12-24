//! Tree-walking evaluator.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use super::ast::*;
use super::builtins;
use super::parser::{self, Names};
use super::value::{JsError, ObjRef, Object, ObjectKind, STACK_LIMIT, Value, num_to_string, stack_addr, str_to_num};

/// Values collected from one generator call before it is considered unbounded.
const GENERATOR_CAP: usize = 10_000;
const GENERATOR_FULL: &str = "generator limit reached";
const STEP_LIMIT: &str = "step limit exceeded";
const MAX_ARRAY: usize = 10_000_000;
const MAX_JOBS: usize = 100_000;

type R<T = Value> = Result<T, JsError>;
type Key = Rc<str>;

/// Embedder hooks for [`super::ObjectKind::Host`] objects. Implementations use interior mutability.
pub trait HostHooks {
    /// `Ok(None)` falls through to expando props, then `undefined`.
    fn get(&self, it: &mut Interp, class: &'static str, id: usize, key: &str) -> Result<Option<Value>, JsError>;
    /// `Ok(false)` stores the value as an expando prop.
    fn set(&self, it: &mut Interp, class: &'static str, id: usize, key: &str, value: &Value) -> Result<bool, JsError>;
}

/// Lexical environment.
pub struct Scope {
    pub vars: RefCell<Vec<(Sym, Value)>>,
    pub parent: Option<Rc<Scope>>,
}

impl Scope {
    fn child(parent: &Rc<Scope>) -> Rc<Scope> {
        Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: Some(parent.clone()) })
    }

    fn declare(&self, sym: Sym, value: Value) {
        let mut vars = self.vars.borrow_mut();
        match vars.iter_mut().find(|v| v.0 == sym) {
            Some(v) => v.1 = value,
            None => vars.push((sym, value)),
        }
    }

    fn lookup(self: &Rc<Self>, sym: Sym) -> Option<Value> {
        let mut cur = Some(self);
        while let Some(s) = cur {
            if let Some(v) = s.vars.borrow().iter().find(|v| v.0 == sym) {
                return Some(v.1.clone());
            }
            cur = s.parent.as_ref();
        }
        None
    }

    fn assign(self: &Rc<Self>, sym: Sym, value: &Value) -> bool {
        let mut cur = Some(self);
        while let Some(s) = cur {
            if let Some(v) = s.vars.borrow_mut().iter_mut().find(|v| v.0 == sym) {
                v.1 = value.clone();
                return true;
            }
            cur = s.parent.as_ref();
        }
        false
    }
}

/// Class-specific part of a constructor.
pub struct ClassInfo {
    derived: bool,
    fields: Vec<(Key, Option<Rc<Func>>)>,
}

/// Script function instance.
pub struct Closure {
    pub func: Rc<Func>,
    pub env: Rc<Scope>,
    /// Object `super` resolves against.
    pub home: Option<ObjRef>,
    pub class: Option<ClassInfo>,
}

enum Flow {
    Normal,
    Break(Option<Sym>),
    Continue(Option<Sym>),
    Return(Value),
}

enum Ref {
    Var(Sym),
    Prop(Value, Value),
}

pub struct Interp {
    pub hooks: Option<Rc<dyn HostHooks>>,
    /// Remaining evaluation steps; exhausted -> `JsError`.
    pub steps: u64,
    /// `console.*` output.
    pub console: Vec<String>,
    names: Names,
    root: Rc<Scope>,
    window: ObjRef,
    hosts: HashMap<(&'static str, usize), ObjRef>,
    jobs: VecDeque<(Value, Vec<Value>)>,
    yields: Vec<Vec<Value>>,
    stack_base: usize,
    depth: usize,
}

fn obj(kind: ObjectKind) -> ObjRef {
    Rc::new(RefCell::new(Object::new(kind, None)))
}

fn array_index(key: &str) -> Option<usize> {
    let b = key.as_bytes();
    let canonical = matches!(b, [b'0'] | [b'1'..=b'9', ..]) && b.len() < 10 && b.iter().all(u8::is_ascii_digit);
    if canonical { key.parse().ok() } else { None }
}

fn num_index(n: f64) -> Option<usize> {
    (n >= 0.0 && n.fract() == 0.0 && n < 1e9).then_some(n as usize)
}

fn char_at(s: &str, i: usize) -> Option<Value> {
    if s.is_ascii() {
        return s.get(i..i + 1).map(Value::str);
    }
    s.chars().nth(i).map(|c| Value::str(c.encode_utf8(&mut [0; 4])))
}

fn to_i32(n: f64) -> i32 {
    if n.is_finite() { n.trunc().rem_euclid(4_294_967_296.0) as u32 as i32 } else { 0 }
}

impl Interp {
    /// Fresh realm with standard builtins and the given step budget.
    pub fn new(steps: u64) -> Self {
        let mut it = Self {
            hooks: None,
            steps,
            console: Vec::new(),
            names: Names::default(),
            root: Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: None }),
            window: obj(ObjectKind::Plain),
            hosts: HashMap::new(),
            jobs: VecDeque::new(),
            yields: Vec::new(),
            stack_base: stack_addr(),
            depth: 0,
        };
        let w = it.window();
        for name in ["window", "globalThis", "self"] {
            it.set_global(name, w.clone());
        }
        it.set_global("undefined", Value::Undefined);
        it.set_global("NaN", Value::Num(f64::NAN));
        it.set_global("Infinity", Value::Num(f64::INFINITY));
        builtins::install(&mut it);
        it
    }

    /// Parses and runs a script in global scope, returning the completion value.
    pub fn eval_script(&mut self, src: &str) -> R {
        if self.depth == 0 {
            self.stack_base = stack_addr();
        }
        let program = parser::parse(src, &mut self.names, self.stack_base)?;
        for &v in &program.vars {
            let name = self.names.name(v);
            if self.window.borrow().own(&name).is_none() {
                self.window.borrow_mut().put_rc(&name, Value::Undefined);
            }
        }
        let root = self.root.clone();
        for (sym, func) in &program.body.funcs {
            let f = self.closure(func, &root, None);
            let name = self.names.name(*sym);
            self.window.borrow_mut().put_rc(&name, f);
        }
        let mut last = Value::Undefined;
        for s in &program.body.stmts {
            if let StmtKind::Expr(e) = &s.kind {
                last = self.eval(e, &root).map_err(|e| at_line(e, s.line))?;
            } else if let Flow::Return(v) = self.exec(s, &root)? {
                return Ok(v);
            }
        }
        Ok(last)
    }

    pub fn call(&mut self, func: &Value, this: &Value, args: &[Value]) -> R {
        let Value::Obj(o) = func else {
            return Err(JsError::new(format!("TypeError: {} is not a function", func.to_js_string())));
        };
        let (native, closure) = match &o.borrow().kind {
            ObjectKind::Native(f) => (Some(f.clone()), None),
            ObjectKind::Function(c) => (None, Some(c.clone())),
            _ => (None, None),
        };
        if self.depth == 0 {
            self.stack_base = stack_addr();
        }
        self.depth += 1;
        let r = match (native, closure) {
            (Some(f), _) => self.tick().and_then(|()| f(self, this, args)),
            (_, Some(c)) => self.call_closure(&c, this, args, None),
            _ => Err(JsError::new("TypeError: object is not a function")),
        };
        self.depth -= 1;
        r
    }

    /// `new ctor(...args)`. Natives receive a fresh object (prototype from `ctor.prototype`) as `this` and may
    /// return a replacement object.
    pub fn construct(&mut self, ctor: &Value, args: &[Value]) -> R {
        self.construct_as(ctor, args, ctor)
    }

    fn construct_as(&mut self, ctor: &Value, args: &[Value], new_target: &Value) -> R {
        let closure = match ctor {
            Value::Obj(o) => match &o.borrow().kind {
                ObjectKind::Function(c) if !c.func.arrow => Some(c.clone()),
                ObjectKind::Native(_) => None,
                _ => return Err(JsError::new("TypeError: value is not a constructor")),
            },
            _ => return Err(JsError::new(format!("TypeError: {} is not a constructor", ctor.to_js_string()))),
        };
        let proto = Self::object_ref(&self.get(new_target, "prototype")?);
        let derived = closure.as_ref().is_some_and(|c| c.class.as_ref().is_some_and(|i| i.derived));
        let this = if derived {
            Value::Undefined
        } else {
            Value::Obj(Rc::new(RefCell::new(Object::new(ObjectKind::Plain, proto.clone()))))
        };
        let Some(c) = closure else {
            let made = self.call(ctor, &this, args)?;
            if let Value::Obj(o) = &made {
                if !Rc::ptr_eq(o, &self.window) && (o.borrow().proto.is_none() || !same(ctor, new_target)) {
                    o.borrow_mut().proto = proto;
                }
                return Ok(made);
            }
            return Ok(this);
        };
        if !derived {
            self.init_fields(ctor, &this)?;
        }
        self.depth += 1;
        let r = self.call_closure(&c, &this, args, Some(new_target));
        self.depth -= 1;
        r
    }

    fn init_fields(&mut self, ctor: &Value, this: &Value) -> R<()> {
        let Value::Obj(o) = ctor else { return Ok(()) };
        let c = match &o.borrow().kind {
            ObjectKind::Function(c) => c.clone(),
            _ => return Ok(()),
        };
        for (key, init) in c.class.iter().flat_map(|i| &i.fields) {
            let v = match init {
                Some(f) => {
                    let f = self.closure(f, &c.env, c.home.clone());
                    self.call(&f, this, &[])?
                }
                None => Value::Undefined,
            };
            if let Value::Obj(t) = this {
                t.borrow_mut().put_rc(key, v);
            }
        }
        Ok(())
    }

    fn call_closure(&mut self, c: &Closure, this: &Value, args: &[Value], new_target: Option<&Value>) -> R {
        self.tick()?;
        let f = &c.func;
        let scope = Scope::child(&c.env);
        {
            let mut vars = scope.vars.borrow_mut();
            if !f.arrow {
                if f.uses_this || new_target.is_some() {
                    vars.push((SYM_THIS, this.clone()));
                }
                if let Some(nt) = new_target {
                    vars.push((SYM_NEW_TARGET, nt.clone()));
                }
                if let Some(h) = c.home.as_ref().filter(|_| f.uses_super) {
                    vars.push((SYM_HOME, Value::Obj(h.clone())));
                }
                if f.uses_args {
                    vars.push((SYM_ARGUMENTS, Value::Obj(obj(ObjectKind::Array(args.to_vec())))));
                }
            }
        }
        for (i, p) in f.params.iter().enumerate() {
            let v = args.get(i).cloned().unwrap_or_default();
            self.bind_default(p, v, Some(DeclKind::Let), &scope)?;
        }
        if let Some(rest) = &f.rest {
            let v = self.new_array(args.get(f.params.len()..).unwrap_or_default().to_vec());
            self.bind(rest, v, Some(DeclKind::Let), &scope)?;
        }
        {
            let mut vars = scope.vars.borrow_mut();
            for &v in &f.vars {
                if !vars.iter().any(|x| x.0 == v) {
                    vars.push((v, Value::Undefined));
                }
            }
        }
        if f.is_gen {
            return self.run_generator(f, &scope);
        }
        let result = self.run_body(&f.body, &scope);
        if f.is_async {
            let promise = self.global("Promise");
            let (method, v) = match result {
                Ok(v) => ("resolve", v),
                Err(e) if self.steps == 0 => return Err(e),
                Err(e) => ("reject", self.error_value(&e)),
            };
            return self.call_method(&promise, method, &[v]);
        }
        let v = result?;
        if new_target.is_some() && !matches!(v, Value::Obj(_)) {
            return Ok(scope.lookup(SYM_THIS).unwrap_or_default());
        }
        Ok(v)
    }

    fn run_body(&mut self, body: &Body, scope: &Rc<Scope>) -> R {
        match body {
            Body::Expr(e) => self.eval(e, scope),
            Body::Block(b) => Ok(match self.exec_in(b, 0, scope)? {
                Flow::Return(v) => v,
                _ => Value::Undefined,
            }),
        }
    }

    fn run_generator(&mut self, f: &Func, scope: &Rc<Scope>) -> R {
        self.yields.push(Vec::new());
        let r = self.run_body(&f.body, scope);
        let items = self.yields.pop().unwrap_or_default();
        let result = match r {
            Ok(v) => v,
            Err(e) if e.message.starts_with(GENERATOR_FULL) => Value::Undefined,
            Err(e) => return Err(e),
        };
        Ok(Value::Obj(obj(ObjectKind::Generator { items, pos: 0, result })))
    }

    fn call_method(&mut self, this: &Value, name: &str, args: &[Value]) -> R {
        let f = self.get(this, name)?;
        self.call(&f, this, args)
    }

    #[inline]
    fn tick(&mut self) -> R<()> {
        if self.steps == 0 {
            return Err(JsError::new(STEP_LIMIT));
        }
        self.steps -= 1;
        if self.stack_base.abs_diff(stack_addr()) > STACK_LIMIT {
            return Err(JsError::new("RangeError: Maximum call stack size exceeded"));
        }
        Ok(())
    }

    // ---- objects -------------------------------------------------------------------------------------------

    pub fn get(&mut self, target: &Value, key: &str) -> R {
        let o = match target {
            Value::Undefined | Value::Null => {
                let what = target.to_js_string();
                return Err(JsError::new(format!("TypeError: Cannot read properties of {what} (reading '{key}')")));
            }
            Value::Str(s) => {
                if key == "length" {
                    let n = if s.is_ascii() { s.len() } else { s.chars().count() };
                    return Ok(Value::Num(n as f64));
                }
                if let Some(i) = array_index(key) {
                    return Ok(char_at(s, i).unwrap_or_default());
                }
                return Ok(builtins::member(self, target, key).unwrap_or_default());
            }
            Value::Obj(o) => o,
            _ => return Ok(builtins::member(self, target, key).unwrap_or_default()),
        };
        if let Some((class, id)) = target.as_host()
            && let Some(h) = self.hooks.clone()
            && let Some(v) = h.get(self, class, id, key)?
        {
            return Ok(v);
        }
        let mut generator = false;
        match &o.borrow().kind {
            ObjectKind::Array(a) => {
                if key == "length" {
                    return Ok(Value::Num(a.len() as f64));
                }
                if let Some(i) = array_index(key) {
                    return Ok(a.get(i).cloned().unwrap_or_default());
                }
            }
            ObjectKind::Generator { .. } => generator = true,
            _ => {}
        }
        let mut cur = Some(o.clone());
        let mut hops = 0;
        while let Some(c) = cur {
            let found = c.borrow().own(key).cloned();
            if let Some(v) = found {
                return self.unslot(v, target);
            }
            hops += 1;
            cur = if hops < 1000 { c.borrow().proto.clone() } else { None };
        }
        if generator && let Some(v) = self.generator_member(o, key) {
            return Ok(v);
        }
        if let Some(v) = self.function_member(target, o, key) {
            return Ok(v);
        }
        Ok(builtins::member(self, target, key).unwrap_or_default())
    }

    /// Resolves an accessor slot by running its getter.
    fn unslot(&mut self, v: Value, this: &Value) -> R {
        let getter = match &v {
            Value::Obj(o) => match &o.borrow().kind {
                ObjectKind::Accessor { get, .. } => get.clone(),
                _ => return Ok(v.clone()),
            },
            _ => return Ok(v),
        };
        getter.map_or(Ok(Value::Undefined), |g| self.call(&g, this, &[]))
    }

    fn function_member(&mut self, target: &Value, o: &ObjRef, key: &str) -> Option<Value> {
        let (arrow, len, name) = match &o.borrow().kind {
            ObjectKind::Function(c) => (c.func.arrow, c.func.params.len(), c.func.name.clone()),
            _ => return None,
        };
        match key {
            "prototype" if !arrow => {
                let p = obj(ObjectKind::Plain);
                p.borrow_mut().put("constructor", target.clone());
                p.borrow_mut().meta.hidden = true;
                o.borrow_mut().put("prototype", Value::Obj(p.clone()));
                Some(Value::Obj(p))
            }
            "length" => Some(Value::Num(len as f64)),
            "name" => Some(Value::Str(name)),
            _ => None,
        }
    }

    fn generator_member(&mut self, o: &ObjRef, key: &str) -> Option<Value> {
        let g = o.clone();
        match key {
            "@@iterator" => Some(self.native("[Symbol.iterator]", |_, this, _| Ok(this.clone()))),
            "next" | "return" => {
                let finish = key == "return";
                Some(self.native(key, move |it, _, args| {
                    let (value, done) = match &mut g.borrow_mut().kind {
                        ObjectKind::Generator { items, pos, result } => {
                            if finish {
                                *pos = items.len();
                                (args.first().cloned().unwrap_or_default(), true)
                            } else if let Some(v) = items.get(*pos) {
                                *pos += 1;
                                (v.clone(), false)
                            } else {
                                (std::mem::take(result), true)
                            }
                        }
                        _ => (Value::Undefined, true),
                    };
                    let r = it.new_object();
                    it.set(&r, "value", value)?;
                    it.set(&r, "done", Value::Bool(done))?;
                    Ok(r)
                }))
            }
            _ => None,
        }
    }

    pub fn set(&mut self, target: &Value, key: &str, value: Value) -> R<()> {
        let o = match target {
            Value::Obj(o) => o,
            Value::Undefined | Value::Null => {
                let what = target.to_js_string();
                return Err(JsError::new(format!("TypeError: Cannot set properties of {what} (setting '{key}')")));
            }
            _ => return Ok(()),
        };
        if o.borrow().meta.frozen {
            return Ok(());
        }
        if let Some((class, id)) = target.as_host()
            && let Some(h) = self.hooks.clone()
            && h.set(self, class, id, key, &value)?
        {
            return Ok(());
        }
        if let ObjectKind::Array(a) = &mut o.borrow_mut().kind {
            let index = array_index(key);
            let want = if key == "length" { num_index(value.to_num()) } else { index.map(|i| (i + 1).max(a.len())) };
            if let Some(n) = want {
                if n > MAX_ARRAY {
                    return Err(JsError::new("RangeError: Invalid array length"));
                }
                a.resize(n, Value::Undefined);
                if let Some(slot) = index.and_then(|i| a.get_mut(i)) {
                    *slot = value;
                }
                return Ok(());
            }
        }
        let mut cur = Some(o.clone());
        let mut hops = 0;
        while let Some(c) = cur {
            let slot = c.borrow().own(key).cloned();
            if let Some(Value::Obj(s)) = &slot
                && let ObjectKind::Accessor { set, .. } = &s.borrow().kind
            {
                return match set.clone() {
                    Some(f) => self.call(&f, target, &[value]).map(|_| ()),
                    None => Ok(()),
                };
            }
            if slot.is_some() {
                break;
            }
            hops += 1;
            cur = if hops < 1000 { c.borrow().proto.clone() } else { None };
        }
        o.borrow_mut().put(key, value);
        Ok(())
    }

    /// Defines or extends a getter/setter pair.
    pub fn define_accessor(&mut self, target: &Value, key: &str, getter: Option<Value>, setter: Option<Value>) {
        let Value::Obj(o) = target else { return };
        let old = o.borrow().own(key).cloned();
        let (mut g, mut s) = (None, None);
        if let Some(Value::Obj(slot)) = old
            && let ObjectKind::Accessor { get, set } = &slot.borrow().kind
        {
            (g, s) = (get.clone(), set.clone());
        }
        let slot = ObjectKind::Accessor { get: getter.or(g), set: setter.or(s) };
        o.borrow_mut().put(key, Value::Obj(obj(slot)));
    }

    fn get_index(&mut self, target: &Value, key: &Value) -> R {
        if let Value::Num(n) = key
            && let Some(i) = num_index(*n)
        {
            match target {
                Value::Obj(o) => {
                    if let ObjectKind::Array(a) = &o.borrow().kind {
                        return Ok(a.get(i).cloned().unwrap_or_default());
                    }
                }
                Value::Str(s) => return Ok(char_at(s, i).unwrap_or_default()),
                _ => {}
            }
        }
        let k = self.key(key)?;
        self.get(target, &k)
    }

    fn set_index(&mut self, target: &Value, key: &Value, value: Value) -> R<()> {
        if let (Value::Num(n), Value::Obj(o)) = (key, target)
            && let Some(i) = num_index(*n)
        {
            let mut b = o.borrow_mut();
            if !b.meta.frozen
                && let ObjectKind::Array(a) = &mut b.kind
                && let Some(slot) = a.get_mut(i)
            {
                *slot = value;
                return Ok(());
            }
        }
        let k = self.key(key)?;
        self.set(target, &k, value)
    }

    fn key(&mut self, v: &Value) -> R<Key> {
        match v {
            Value::Str(s) => Ok(s.clone()),
            v => Ok(Rc::from(self.to_str(v)?)),
        }
    }

    /// Own enumerable string keys in insertion order (integer-like keys first).
    pub fn keys(&self, target: &Value) -> Vec<String> {
        let o = match target {
            Value::Obj(o) => o.borrow(),
            Value::Str(s) => return (0..s.chars().count()).map(|i| i.to_string()).collect(),
            _ => return Vec::new(),
        };
        let mut out: Vec<String> = match &o.kind {
            ObjectKind::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
            _ => Vec::new(),
        };
        if o.meta.hidden {
            return out;
        }
        let function = matches!(o.kind, ObjectKind::Function(_) | ObjectKind::Native(_));
        let names = o.props.iter().map(|p| &*p.0);
        let names = names.filter(|k| !k.starts_with("@@") && !(function && matches!(*k, "prototype" | "name")));
        let (mut ints, rest): (Vec<_>, Vec<_>) = names.map(str::to_string).partition(|k| array_index(k).is_some());
        ints.sort_by_key(|k| array_index(k));
        out.extend(ints);
        out.extend(rest);
        out
    }

    pub fn global(&self, name: &str) -> Value {
        if let Some(v) = self.names.lookup(name).and_then(|s| self.root.lookup(s)) {
            return v;
        }
        self.window.borrow().own(name).cloned().unwrap_or_default()
    }

    /// Defines a global; also visible as a property of `window` / `globalThis` / `self`.
    pub fn set_global(&mut self, name: &str, value: Value) {
        self.window.borrow_mut().put(name, value);
    }

    /// The global object (`window === globalThis === self`); assignments to its properties create globals.
    pub fn window(&self) -> Value {
        Value::Obj(self.window.clone())
    }

    pub fn new_object(&mut self) -> Value {
        Value::Obj(obj(ObjectKind::Plain))
    }

    pub fn new_array(&mut self, items: Vec<Value>) -> Value {
        Value::Obj(obj(ObjectKind::Array(items)))
    }

    pub fn native(
        &mut self,
        name: &str,
        f: impl Fn(&mut Interp, &Value, &[Value]) -> Result<Value, JsError> + 'static,
    ) -> Value {
        let o = obj(ObjectKind::Native(Rc::new(f)));
        o.borrow_mut().put("name", Value::str(name));
        Value::Obj(o)
    }

    /// Identity-preserving: the same `(class, id)` always yields the same object.
    pub fn host(&mut self, class: &'static str, id: usize) -> Value {
        Value::Obj(self.hosts.entry((class, id)).or_insert_with(|| obj(ObjectKind::Host { class, id })).clone())
    }

    /// Schedules `func(...args)` for [`Interp::drain_jobs`].
    pub fn queue_job(&mut self, func: Value, args: Vec<Value>) {
        self.jobs.push_back((func, args));
    }

    /// Runs queued microtasks / `setTimeout(0)` / `requestAnimationFrame` callbacks (bounded).
    pub fn drain_jobs(&mut self) -> Result<(), JsError> {
        for _ in 0..MAX_JOBS {
            let Some((f, args)) = self.jobs.pop_front() else { return Ok(()) };
            self.call(&f, &Value::Undefined, &args)?;
        }
        self.jobs.clear();
        Err(JsError::new("job limit exceeded"))
    }

    /// Shared handle for [`Value::Obj`] payloads.
    pub fn object_ref(v: &Value) -> Option<ObjRef> {
        match v {
            Value::Obj(o) => Some(o.clone()),
            _ => None,
        }
    }

    /// Collects any iterable or array-like.
    pub fn iterate(&mut self, v: &Value) -> Result<Vec<Value>, JsError> {
        match v {
            Value::Str(s) => return Ok(s.chars().map(|c| Value::str(c.encode_utf8(&mut [0; 4]))).collect()),
            Value::Obj(o) => match &mut o.borrow_mut().kind {
                ObjectKind::Array(a) => return Ok(a.clone()),
                ObjectKind::Generator { items, pos, .. } => {
                    let rest = items.get(*pos..).unwrap_or_default().to_vec();
                    *pos = items.len();
                    return Ok(rest);
                }
                _ => {}
            },
            _ => return Err(JsError::new(format!("TypeError: {} is not iterable", v.to_js_string()))),
        }
        let factory = self.get(v, "@@iterator")?;
        if factory.is_function() {
            let iter = self.call(&factory, v, &[])?;
            if !same(&iter, v) && (iter.as_array().is_some() || is_generator(&iter)) {
                return self.iterate(&iter);
            }
            let next = self.get(&iter, "next")?;
            let mut out = Vec::new();
            while out.len() < GENERATOR_CAP {
                let step = self.call(&next, &iter, &[])?;
                if self.get(&step, "done")?.truthy() {
                    break;
                }
                out.push(self.get(&step, "value")?);
            }
            return Ok(out);
        }
        let len = self.get(v, "length")?;
        let Some(n) = num_index(len.to_num()).filter(|n| *n <= MAX_ARRAY && !len.is_nullish()) else {
            return Err(JsError::new("TypeError: object is not iterable"));
        };
        (0..n).map(|i| self.get(v, &i.to_string())).collect()
    }

    // ---- conversions ---------------------------------------------------------------------------------------

    fn prim(&mut self, v: &Value, string: bool) -> R {
        let Value::Obj(o) = v else { return Ok(v.clone()) };
        if matches!(o.borrow().kind, ObjectKind::Array(_) | ObjectKind::Function(_) | ObjectKind::Native(_)) {
            return Ok(Value::Str(Rc::from(v.to_js_string())));
        }
        for m in if string { ["toString", "valueOf"] } else { ["valueOf", "toString"] } {
            let f = self.get(v, m)?;
            if f.is_function() {
                let r = self.call(&f, v, &[])?;
                if !matches!(r, Value::Obj(_)) {
                    return Ok(r);
                }
            }
        }
        Ok(Value::Str(Rc::from(v.to_js_string())))
    }

    /// Full `ToNumber`, honouring `valueOf` / `toString`.
    pub fn to_number(&mut self, v: &Value) -> Result<f64, JsError> {
        Ok(match v {
            Value::Num(n) => *n,
            Value::Obj(_) => self.prim(v, false)?.to_num(),
            v => v.to_num(),
        })
    }

    /// Full `ToString`, honouring `toString` / `valueOf`.
    pub fn to_str(&mut self, v: &Value) -> Result<String, JsError> {
        Ok(match v {
            Value::Obj(_) => self.prim(v, true)?.to_js_string(),
            v => v.to_js_string(),
        })
    }

    /// Value seen by `catch` for an error.
    pub fn error_value(&mut self, e: &JsError) -> Value {
        if let Some(v) = &e.value {
            return v.clone();
        }
        let msg = e.message.rfind(" (line ").and_then(|i| e.message.get(..i)).unwrap_or(&e.message);
        let (class, text) = match msg.split_once(": ") {
            Some((c, t)) if c.ends_with("Error") && !c.contains(' ') => (c, t),
            _ => ("Error", msg),
        };
        let ctor = self.global(class);
        if ctor.is_function()
            && let Ok(v) = self.construct(&ctor, &[Value::str(text)])
        {
            return v;
        }
        let v = self.new_object();
        if let Value::Obj(o) = &v {
            o.borrow_mut().put("name", Value::str(class));
            o.borrow_mut().put("message", Value::str(text));
        }
        v
    }

    fn thrown(&mut self, v: Value) -> JsError {
        let mut message = v.to_js_string();
        if matches!(v, Value::Obj(_)) {
            let name = self.get(&v, "name").unwrap_or_default();
            let text = self.get(&v, "message").unwrap_or_default();
            if !text.is_nullish() {
                let name = if name.is_nullish() { "Error".to_string() } else { name.to_js_string() };
                message = format!("{name}: {}", text.to_js_string());
            }
        }
        JsError { message, value: Some(v) }
    }

    // ---- statements ----------------------------------------------------------------------------------------

    fn exec_block(&mut self, b: &Block, scope: &Rc<Scope>) -> R<Flow> {
        if b.scoped { self.exec_in(b, 0, &Scope::child(scope)) } else { self.exec_in(b, 0, scope) }
    }

    fn exec_in(&mut self, b: &Block, from: usize, scope: &Rc<Scope>) -> R<Flow> {
        for (sym, func) in &b.funcs {
            let f = self.closure(func, scope, None);
            scope.declare(*sym, f);
        }
        for s in b.stmts.iter().skip(from) {
            match self.exec(s, scope)? {
                Flow::Normal => {}
                f => return Ok(f),
            }
        }
        Ok(Flow::Normal)
    }

    fn exec(&mut self, s: &Stmt, scope: &Rc<Scope>) -> R<Flow> {
        self.exec_kind(&s.kind, scope, None).map_err(|e| at_line(e, s.line))
    }

    fn exec_kind(&mut self, kind: &StmtKind, scope: &Rc<Scope>, label: Option<Sym>) -> R<Flow> {
        self.tick()?;
        match kind {
            StmtKind::Empty => {}
            StmtKind::Expr(e) => {
                self.eval(e, scope)?;
            }
            StmtKind::Decl(kind, list) => self.declare(*kind, list, scope)?,
            StmtKind::Class(c) => {
                let v = self.class(c, scope)?;
                if let Some(n) = c.name {
                    scope.declare(n, v);
                }
            }
            StmtKind::Return(e) => {
                return Ok(Flow::Return(match e {
                    Some(e) => self.eval(e, scope)?,
                    None => Value::Undefined,
                }));
            }
            StmtKind::If(c, a, b) => {
                if self.eval(c, scope)?.truthy() {
                    return self.exec(a, scope);
                }
                if let Some(b) = b {
                    return self.exec(b, scope);
                }
            }
            StmtKind::For(l) => return self.for_loop(l, scope, label),
            StmtKind::ForEach(l) => return self.for_each(l, scope, label),
            StmtKind::While(c, body) => {
                while self.eval(c, scope)?.truthy() {
                    let f = self.exec(body, scope)?;
                    if let Some(out) = loop_exit(f, label) {
                        return Ok(out);
                    }
                }
            }
            StmtKind::DoWhile(body, c) => loop {
                let f = self.exec(body, scope)?;
                if let Some(out) = loop_exit(f, label) {
                    return Ok(out);
                }
                if !self.eval(c, scope)?.truthy() {
                    break;
                }
            },
            StmtKind::Block(b) => return self.exec_block(b, scope),
            StmtKind::Break(l) => return Ok(Flow::Break(*l)),
            StmtKind::Continue(l) => return Ok(Flow::Continue(*l)),
            StmtKind::Throw(e) => {
                let v = self.eval(e, scope)?;
                return Err(self.thrown(v));
            }
            StmtKind::Try(t) => return self.try_stmt(t, scope),
            StmtKind::Switch(sw) => {
                let v = self.eval(&sw.disc, scope)?;
                let inner = Scope::child(scope);
                let mut start = None;
                for (test, at) in &sw.cases {
                    if let Some(t) = test
                        && self.eval(t, &inner)?.strict_eq(&v)
                    {
                        start = Some(*at);
                        break;
                    }
                }
                let default = || sw.cases.iter().find(|c| c.0.is_none()).map(|c| c.1);
                if let Some(at) = start.or_else(default) {
                    match self.exec_in(&sw.body, at, &inner)? {
                        Flow::Break(None) => {}
                        f => return Ok(f),
                    }
                }
            }
            StmtKind::Labeled(l, body) => {
                return Ok(match self.exec_kind(&body.kind, scope, Some(*l))? {
                    Flow::Break(Some(b)) if b == *l => Flow::Normal,
                    f => f,
                });
            }
        }
        Ok(Flow::Normal)
    }

    fn declare(&mut self, kind: DeclKind, list: &[(Pat, Option<Expr>)], scope: &Rc<Scope>) -> R<()> {
        for (pat, init) in list {
            let v = match init {
                Some(e) => self.eval(e, scope)?,
                None if kind == DeclKind::Var => continue,
                None => Value::Undefined,
            };
            self.bind(pat, v, Some(kind), scope)?;
        }
        Ok(())
    }

    fn for_loop(&mut self, l: &ForLoop, scope: &Rc<Scope>, label: Option<Sym>) -> R<Flow> {
        let mut env = Scope::child(scope);
        match &l.init {
            ForInit::None => {}
            ForInit::Decl(kind, list) => self.declare(*kind, list, &env)?,
            ForInit::Expr(e) => {
                self.eval(e, &env)?;
            }
        }
        loop {
            if let Some(t) = &l.test
                && !self.eval(t, &env)?.truthy()
            {
                return Ok(Flow::Normal);
            }
            let f = self.exec(&l.body, &env)?;
            if let Some(out) = loop_exit(f, label) {
                return Ok(out);
            }
            if l.per_iter {
                let vars = env.vars.borrow().clone();
                env = Rc::new(Scope { vars: RefCell::new(vars), parent: Some(scope.clone()) });
            }
            if let Some(u) = &l.update {
                self.eval(u, &env)?;
            }
        }
    }

    fn for_each(&mut self, l: &ForEach, scope: &Rc<Scope>, label: Option<Sym>) -> R<Flow> {
        let v = self.eval(&l.iter, scope)?;
        let items = if l.of {
            self.iterate(&v)?
        } else {
            self.keys(&v).iter().map(|k| Value::str(k)).collect()
        };
        for item in items {
            let env = Scope::child(scope);
            let item = if l.awaits { self.await_value(item)? } else { item };
            self.bind(&l.pat, item, l.decl, &env)?;
            let f = self.exec(&l.body, &env)?;
            if let Some(out) = loop_exit(f, label) {
                return Ok(out);
            }
        }
        Ok(Flow::Normal)
    }

    fn try_stmt(&mut self, t: &Try, scope: &Rc<Scope>) -> R<Flow> {
        let mut r = self.exec_block(&t.block, scope);
        if let Err(e) = &r
            && self.steps > 0
            && !e.message.starts_with(GENERATOR_FULL)
            && let Some(h) = &t.handler
        {
            let env = Scope::child(scope);
            let v = self.error_value(e);
            r = match &t.param {
                Some(p) => self.bind(p, v, Some(DeclKind::Let), &env),
                None => Ok(()),
            }
            .and_then(|()| self.exec_block(h, &env));
        }
        if let Some(f) = &t.finalizer {
            match self.exec_block(f, scope)? {
                Flow::Normal => {}
                f => return Ok(f),
            }
        }
        r
    }

    // ---- patterns ------------------------------------------------------------------------------------------

    fn bind_default(&mut self, p: &PatDefault, v: Value, kind: Option<DeclKind>, scope: &Rc<Scope>) -> R<()> {
        let v = match (&v, &p.default) {
            (Value::Undefined, Some(d)) => self.eval(d, scope)?,
            _ => v,
        };
        self.bind(&p.pat, v, kind, scope)
    }

    fn bind(&mut self, pat: &Pat, v: Value, kind: Option<DeclKind>, scope: &Rc<Scope>) -> R<()> {
        self.tick()?;
        match pat {
            Pat::Ident(s) => match kind {
                Some(DeclKind::Let | DeclKind::Const) => scope.declare(*s, v),
                _ => self.assign_var(*s, v, scope),
            },
            Pat::Expr(e) => {
                let r = self.reference(e, scope)?;
                self.write(&r, v, scope)?;
            }
            Pat::Array(items, rest) => {
                let values = self.iterate(&v)?;
                let mut it = values.into_iter();
                for p in items {
                    let v = it.next().unwrap_or_default();
                    if let Some(p) = p {
                        self.bind_default(p, v, kind, scope)?;
                    }
                }
                if let Some(rest) = rest {
                    let v = self.new_array(it.collect());
                    self.bind(rest, v, kind, scope)?;
                }
            }
            Pat::Object(props, rest) => {
                if v.is_nullish() {
                    let what = v.to_js_string();
                    return Err(JsError::new(format!("TypeError: Cannot destructure '{what}'")));
                }
                let mut used = Vec::new();
                for (key, p) in props {
                    let k = self.prop_key(key, scope)?;
                    let item = self.get(&v, &k)?;
                    self.bind_default(p, item, kind, scope)?;
                    used.push(k);
                }
                if let Some(rest) = rest {
                    let out = self.new_object();
                    for k in self.keys(&v) {
                        if !used.iter().any(|u| **u == *k) {
                            let item = self.get(&v, &k)?;
                            self.set(&out, &k, item)?;
                        }
                    }
                    self.bind(rest, out, kind, scope)?;
                }
            }
        }
        Ok(())
    }

    fn prop_key(&mut self, k: &PropKey, scope: &Rc<Scope>) -> R<Key> {
        match k {
            PropKey::Static(s) => Ok(s.clone()),
            PropKey::Computed(e) => {
                let v = self.eval(e, scope)?;
                self.key(&v)
            }
        }
    }

    fn assign_var(&mut self, sym: Sym, v: Value, scope: &Rc<Scope>) {
        if !scope.assign(sym, &v) {
            let name = self.names.name(sym);
            self.window.borrow_mut().put_rc(&name, v);
        }
    }

    fn reference(&mut self, e: &Expr, scope: &Rc<Scope>) -> R<Ref> {
        Ok(match e {
            Expr::Ident(s, _) => Ref::Var(*s),
            Expr::Member { obj, key, .. } => Ref::Prop(self.eval(obj, scope)?, Value::Str(key.clone())),
            Expr::Index { obj, key, .. } => {
                let o = self.eval(obj, scope)?;
                Ref::Prop(o, self.eval(key, scope)?)
            }
            Expr::SuperMember(k) => {
                let this = scope.lookup(SYM_THIS).unwrap_or_default();
                Ref::Prop(this, self.eval(k, scope)?)
            }
            Expr::Chain(e) => return self.reference(e, scope),
            _ => return Err(JsError::new("SyntaxError: Invalid assignment target")),
        })
    }

    fn read(&mut self, r: &Ref, scope: &Rc<Scope>) -> R {
        match r {
            Ref::Var(s) => self.ident(*s, scope),
            Ref::Prop(o, k) => self.get_index(o, k),
        }
    }

    fn write(&mut self, r: &Ref, v: Value, scope: &Rc<Scope>) -> R<()> {
        match r {
            Ref::Var(s) => {
                self.assign_var(*s, v, scope);
                Ok(())
            }
            Ref::Prop(o, k) => self.set_index(o, k, v),
        }
    }

    fn ident(&mut self, sym: Sym, scope: &Rc<Scope>) -> R {
        if let Some(v) = scope.lookup(sym) {
            return Ok(v);
        }
        match sym {
            SYM_THIS => return Ok(self.window()),
            SYM_NEW_TARGET | SYM_ARGUMENTS | SYM_HOME => return Ok(Value::Undefined),
            _ => {}
        }
        let name = self.names.name(sym);
        let v = self.window.borrow().own(&name).cloned();
        match v {
            Some(v) => {
                let w = self.window();
                self.unslot(v, &w)
            }
            None => Err(JsError::new(format!("ReferenceError: {name} is not defined"))),
        }
    }

    // ---- expressions ---------------------------------------------------------------------------------------

    fn closure(&mut self, func: &Rc<Func>, env: &Rc<Scope>, home: Option<ObjRef>) -> Value {
        let env = if let Some(s) = func.self_sym { (Scope::child(env), Some(s)) } else { (env.clone(), None) };
        let c = Closure { func: func.clone(), env: env.0.clone(), home, class: None };
        let v = Value::Obj(obj(ObjectKind::Function(Rc::new(c))));
        if let Some(s) = env.1 {
            env.0.declare(s, v.clone());
        }
        v
    }

    fn class(&mut self, c: &Rc<Class>, scope: &Rc<Scope>) -> R {
        let env = Scope::child(scope);
        let parent = match &c.parent {
            Some(p) => Some(self.eval(p, &env)?),
            None => None,
        };
        let parent_proto = match &parent {
            Some(Value::Null) | None => None,
            Some(p) if p.is_function() => Self::object_ref(&self.get(p, "prototype")?),
            Some(p) => {
                let what = p.to_js_string();
                return Err(JsError::new(format!("TypeError: Class extends value {what} is not a constructor")));
            }
        };
        let proto = Rc::new(RefCell::new(Object::new(ObjectKind::Plain, parent_proto)));
        proto.borrow_mut().meta.hidden = true;
        let mut keys = Vec::with_capacity(c.members.len());
        let mut fields = Vec::new();
        for m in &c.members {
            let k = self.prop_key(&m.key, &env)?;
            if let (MemberKind::Field(init), false) = (&m.kind, m.is_static) {
                fields.push((k.clone(), init.clone()));
            }
            keys.push(k);
        }
        let derived = parent.as_ref().is_some_and(Value::is_function);
        let func = c.ctor.clone().unwrap_or_else(|| Rc::new(default_ctor(c, derived)));
        let closure =
            Closure { func, env: env.clone(), home: Some(proto.clone()), class: Some(ClassInfo { derived, fields }) };
        let parent_obj = parent.as_ref().and_then(Self::object_ref);
        let ctor_obj = Rc::new(RefCell::new(Object::new(ObjectKind::Function(Rc::new(closure)), parent_obj)));
        let ctor = Value::Obj(ctor_obj.clone());
        ctor_obj.borrow_mut().put("prototype", Value::Obj(proto.clone()));
        proto.borrow_mut().put("constructor", ctor.clone());
        if let Some(n) = c.name {
            env.declare(n, ctor.clone());
        }
        for (m, key) in c.members.iter().zip(&keys) {
            let target = if m.is_static { &ctor_obj } else { &proto };
            let target_v = Value::Obj(target.clone());
            match &m.kind {
                MemberKind::Method(f) => {
                    let f = self.closure(f, &env, Some(target.clone()));
                    target.borrow_mut().put_rc(key, f);
                }
                MemberKind::Get(f) => {
                    let f = self.closure(f, &env, Some(target.clone()));
                    self.define_accessor(&target_v, key, Some(f), None);
                }
                MemberKind::Set(f) => {
                    let f = self.closure(f, &env, Some(target.clone()));
                    self.define_accessor(&target_v, key, None, Some(f));
                }
                MemberKind::Field(init) if m.is_static => {
                    let v = match init {
                        Some(f) => {
                            let f = self.closure(f, &env, Some(target.clone()));
                            self.call(&f, &ctor, &[])?
                        }
                        None => Value::Undefined,
                    };
                    target.borrow_mut().put_rc(key, v);
                }
                MemberKind::Field(_) => {}
                MemberKind::StaticBlock(f) => {
                    let f = self.closure(f, &env, Some(target.clone()));
                    self.call(&f, &ctor, &[])?;
                }
            }
        }
        Ok(ctor)
    }

    fn args(&mut self, items: &[Item], scope: &Rc<Scope>) -> R<Vec<Value>> {
        let mut out = Vec::with_capacity(items.len());
        for i in items {
            match i {
                Item::One(e) => out.push(self.eval(e, scope)?),
                Item::Spread(e) => {
                    let v = self.eval(e, scope)?;
                    out.extend(self.iterate(&v)?);
                }
                Item::Hole => out.push(Value::Undefined),
            }
        }
        Ok(out)
    }

    fn super_base(&mut self, scope: &Rc<Scope>) -> Value {
        match scope.lookup(SYM_HOME) {
            Some(Value::Obj(h)) => h.borrow().proto.clone().map_or(Value::Undefined, Value::Obj),
            _ => Value::Undefined,
        }
    }

    fn super_get(&mut self, key: &Expr, scope: &Rc<Scope>) -> R {
        let k = self.eval(key, scope)?;
        let k = self.key(&k)?;
        let this = scope.lookup(SYM_THIS).unwrap_or_default();
        let mut cur = Self::object_ref(&self.super_base(scope));
        while let Some(c) = cur {
            let found = c.borrow().own(&k).cloned();
            if let Some(v) = found {
                return self.unslot(v, &this);
            }
            cur = c.borrow().proto.clone();
        }
        Ok(builtins::member(self, &this, &k).unwrap_or_default())
    }

    /// Evaluates member/call chains; `None` when an optional link short-circuited. The second value is the
    /// receiver for a subsequent call.
    fn chain(&mut self, e: &Expr, scope: &Rc<Scope>) -> R<Option<(Value, Value)>> {
        match e {
            Expr::Member { obj, key, opt, line } => {
                let Some((o, _)) = self.chain(obj, scope)? else { return Ok(None) };
                if *opt && o.is_nullish() {
                    return Ok(None);
                }
                let v = self.get(&o, key).map_err(|e| at_line(e, *line))?;
                Ok(Some((v, o)))
            }
            Expr::Index { obj, key, opt, line } => {
                let Some((o, _)) = self.chain(obj, scope)? else { return Ok(None) };
                if *opt && o.is_nullish() {
                    return Ok(None);
                }
                let k = self.eval(key, scope)?;
                let v = self.get_index(&o, &k).map_err(|e| at_line(e, *line))?;
                Ok(Some((v, o)))
            }
            Expr::Call { callee, args, opt, line } => {
                self.tick()?;
                let Some((f, this)) = self.chain(callee, scope)? else { return Ok(None) };
                if *opt && f.is_nullish() {
                    return Ok(None);
                }
                let args = self.args(args, scope)?;
                if !f.is_function() {
                    let what = self.describe(callee);
                    return Err(at_line(JsError::new(format!("TypeError: {what} is not a function")), *line));
                }
                let v = self.call(&f, &this, &args).map_err(|e| at_line(e, *line))?;
                Ok(Some((v, Value::Undefined)))
            }
            Expr::SuperMember(k) => {
                let v = self.super_get(k, scope)?;
                Ok(Some((v, scope.lookup(SYM_THIS).unwrap_or_default())))
            }
            // Parenthesised optional chains keep their receiver.
            Expr::Chain(inner) => Ok(Some(self.chain(inner, scope)?.unwrap_or_default())),
            e => Ok(Some((self.eval(e, scope)?, Value::Undefined))),
        }
    }

    fn describe(&self, e: &Expr) -> String {
        match e {
            Expr::Ident(s, _) => self.names.name(*s).to_string(),
            Expr::Member { obj, key, .. } => format!("{}.{key}", self.describe(obj)),
            Expr::Index { obj, .. } => format!("{}[...]", self.describe(obj)),
            Expr::Call { callee, .. } => format!("{}(...)", self.describe(callee)),
            Expr::Chain(e) => self.describe(e),
            _ => "(intermediate value)".into(),
        }
    }

    fn await_value(&mut self, v: Value) -> R {
        if !matches!(v, Value::Obj(_)) {
            return Ok(v);
        }
        let then = self.get(&v, "then")?;
        if !then.is_function() {
            return Ok(v);
        }
        let slot: Rc<Cell<Option<Result<Value, Value>>>> = Rc::new(Cell::new(None));
        let (a, b) = (slot.clone(), slot.clone());
        let ok = self.native("", move |_, _, args| {
            a.set(Some(Ok(args.first().cloned().unwrap_or_default())));
            Ok(Value::Undefined)
        });
        let fail = self.native("", move |_, _, args| {
            b.set(Some(Err(args.first().cloned().unwrap_or_default())));
            Ok(Value::Undefined)
        });
        self.call(&then, &v, &[ok, fail])?;
        self.drain_jobs()?;
        match slot.take() {
            Some(Ok(v)) => Ok(v),
            Some(Err(e)) => Err(self.thrown(e)),
            None => Ok(Value::Undefined),
        }
    }

    fn eval(&mut self, e: &Expr, scope: &Rc<Scope>) -> R {
        self.tick()?;
        Ok(match e {
            Expr::Undefined => Value::Undefined,
            Expr::Null => Value::Null,
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Num(n) => Value::Num(*n),
            Expr::Str(s) => Value::Str(s.clone()),
            Expr::Ident(s, line) => return self.ident(*s, scope).map_err(|e| at_line(e, *line)),
            Expr::Member { .. } | Expr::Index { .. } | Expr::Call { .. } | Expr::Chain(_) | Expr::SuperMember(_) => {
                self.chain(e, scope)?.unwrap_or_default().0
            }
            Expr::Binary(op, a, b) => {
                let a = self.eval(a, scope)?;
                let b = self.eval(b, scope)?;
                return self.binary(*op, &a, &b);
            }
            Expr::Logic(op, a, b) => {
                let a = self.eval(a, scope)?;
                if keeps_left(*op, &a) { a } else { self.eval(b, scope)? }
            }
            Expr::Cond(c, a, b) => {
                let take = self.eval(c, scope)?.truthy();
                return self.eval(if take { a } else { b }, scope);
            }
            Expr::Unary(op, a) => {
                let v = self.eval(a, scope)?;
                match op {
                    UnOp::Not => Value::Bool(!v.truthy()),
                    UnOp::Neg => Value::Num(-self.to_number(&v)?),
                    UnOp::Plus => Value::Num(self.to_number(&v)?),
                    UnOp::BitNot => Value::Num(f64::from(!to_i32(self.to_number(&v)?))),
                    UnOp::Void => Value::Undefined,
                }
            }
            Expr::Typeof(a) => {
                let v = match &**a {
                    Expr::Ident(s, _) => self.ident(*s, scope).unwrap_or_default(),
                    a => self.eval(a, scope)?,
                };
                Value::str(v.type_of())
            }
            Expr::Update { target, delta, prefix } => {
                let r = self.reference(target, scope)?;
                let v = self.read(&r, scope)?;
                let old = self.to_number(&v)?;
                self.write(&r, Value::Num(old + delta), scope)?;
                Value::Num(if *prefix { old + delta } else { old })
            }
            Expr::Assign(pat, v) => {
                if let Pat::Expr(target) = &**pat {
                    let r = self.reference(target, scope)?;
                    let v = self.eval(v, scope)?;
                    self.write(&r, v.clone(), scope)?;
                    return Ok(v);
                }
                let v = self.eval(v, scope)?;
                self.bind(pat, v.clone(), None, scope)?;
                v
            }
            Expr::AssignOp(op, target, v) => {
                let r = self.reference(target, scope)?;
                let a = self.read(&r, scope)?;
                let b = self.eval(v, scope)?;
                let v = self.binary(*op, &a, &b)?;
                self.write(&r, v.clone(), scope)?;
                v
            }
            Expr::AssignLogic(op, target, v) => {
                let r = self.reference(target, scope)?;
                let a = self.read(&r, scope)?;
                if keeps_left(*op, &a) {
                    return Ok(a);
                }
                let v = self.eval(v, scope)?;
                self.write(&r, v.clone(), scope)?;
                v
            }
            Expr::Template(t) => {
                let mut s = String::new();
                for (i, part) in t.cooked.iter().enumerate() {
                    s.push_str(part);
                    if let Some(e) = t.exprs.get(i) {
                        let v = self.eval(e, scope)?;
                        s.push_str(&self.to_str(&v)?);
                    }
                }
                Value::Str(Rc::from(s))
            }
            Expr::Tagged(tag, t) => {
                let (f, this) = self.chain(tag, scope)?.unwrap_or_default();
                let strings = self.new_array(t.cooked.iter().cloned().map(Value::Str).collect());
                let raw = self.new_array(t.raw.iter().cloned().map(Value::Str).collect());
                self.set(&strings, "raw", raw)?;
                let mut args = vec![strings];
                for e in &t.exprs {
                    args.push(self.eval(e, scope)?);
                }
                return self.call(&f, &this, &args);
            }
            Expr::Regex(src, flags) => {
                let ctor = self.global("RegExp");
                return self.construct(&ctor, &[Value::Str(src.clone()), Value::Str(flags.clone())]);
            }
            Expr::Array(items) => {
                let items = self.args(items, scope)?;
                self.new_array(items)
            }
            Expr::Object(props) => return self.object(props, scope),
            Expr::Func(f) => self.closure(f, scope, None),
            Expr::Class(c) => return self.class(c, scope),
            Expr::Delete(t) => {
                match self.reference(t, scope) {
                    Ok(Ref::Prop(Value::Obj(o), k)) => {
                        let k = self.key(&k)?;
                        let mut b = o.borrow_mut();
                        if let (ObjectKind::Array(a), Some(i)) = (&mut b.kind, array_index(&k)) {
                            if let Some(slot) = a.get_mut(i) {
                                *slot = Value::Undefined;
                            }
                        } else if !b.meta.frozen {
                            b.remove(&k);
                        }
                    }
                    Err(e) if self.steps == 0 => return Err(e),
                    _ => {}
                }
                Value::Bool(true)
            }
            Expr::Seq(list) => {
                let mut last = Value::Undefined;
                for e in list {
                    last = self.eval(e, scope)?;
                }
                last
            }
            Expr::New { callee, args, line } => {
                let f = self.eval(callee, scope)?;
                let args = self.args(args, scope)?;
                if !f.is_function() {
                    let what = self.describe(callee);
                    return Err(at_line(JsError::new(format!("TypeError: {what} is not a constructor")), *line));
                }
                return self.construct(&f, &args).map_err(|e| at_line(e, *line));
            }
            Expr::SuperCall(args, line) => {
                let args = self.args(args, scope)?;
                let home = scope.lookup(SYM_HOME).unwrap_or_default();
                let ctor = self.get(&home, "constructor")?;
                let parent = match &ctor {
                    Value::Obj(c) => c.borrow().proto.clone().map_or(Value::Undefined, Value::Obj),
                    _ => Value::Undefined,
                };
                let target = scope.lookup(SYM_NEW_TARGET).unwrap_or_else(|| ctor.clone());
                let this = self.construct_as(&parent, &args, &target).map_err(|e| at_line(e, *line))?;
                scope.assign(SYM_THIS, &this);
                self.init_fields(&ctor, &this)?;
                this
            }
            Expr::Yield(v, delegate) => {
                let v = match v {
                    Some(v) => self.eval(v, scope)?,
                    None => Value::Undefined,
                };
                let items = if *delegate { self.iterate(&v)? } else { vec![v] };
                if let Some(out) = self.yields.last_mut() {
                    out.extend(items);
                    if out.len() >= GENERATOR_CAP {
                        return Err(JsError::new(GENERATOR_FULL));
                    }
                }
                Value::Undefined
            }
            Expr::Await(v) => {
                let v = self.eval(v, scope)?;
                return self.await_value(v);
            }
        })
    }

    fn object(&mut self, props: &[Prop], scope: &Rc<Scope>) -> R {
        let o = obj(ObjectKind::Plain);
        let v = Value::Obj(o.clone());
        for p in props {
            match p {
                Prop::Value(k, e) => {
                    let k = self.prop_key(k, scope)?;
                    let value = match e {
                        Expr::Func(f) if f.uses_super => self.closure(f, scope, Some(o.clone())),
                        e => self.eval(e, scope)?,
                    };
                    if &*k == "__proto__" {
                        o.borrow_mut().proto = Self::object_ref(&value);
                    } else {
                        o.borrow_mut().put_rc(&k, value);
                    }
                }
                Prop::Get(k, f) => {
                    let k = self.prop_key(k, scope)?;
                    let f = self.closure(f, scope, Some(o.clone()));
                    self.define_accessor(&v, &k, Some(f), None);
                }
                Prop::Set(k, f) => {
                    let k = self.prop_key(k, scope)?;
                    let f = self.closure(f, scope, Some(o.clone()));
                    self.define_accessor(&v, &k, None, Some(f));
                }
                Prop::Spread(e) => {
                    let src = self.eval(e, scope)?;
                    for k in self.keys(&src) {
                        let item = self.get(&src, &k)?;
                        o.borrow_mut().put(&k, item);
                    }
                }
            }
        }
        Ok(v)
    }

    fn binary(&mut self, op: BinOp, a: &Value, b: &Value) -> R {
        if let (Value::Num(x), Value::Num(y)) = (a, b)
            && let Some(v) = num_op(op, *x, *y)
        {
            return Ok(v);
        }
        Ok(match op {
            BinOp::StrictEq => Value::Bool(a.strict_eq(b)),
            BinOp::StrictNe => Value::Bool(!a.strict_eq(b)),
            BinOp::Eq => Value::Bool(self.loose_eq(a, b)?),
            BinOp::Ne => Value::Bool(!self.loose_eq(a, b)?),
            BinOp::Add => {
                let (a, b) = (self.prim(a, false)?, self.prim(b, false)?);
                if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
                    let mut s = a.to_js_string();
                    s.push_str(&b.to_js_string());
                    Value::Str(Rc::from(s))
                } else {
                    Value::Num(a.to_num() + b.to_num())
                }
            }
            BinOp::In => {
                let k = self.key(a)?;
                Value::Bool(self.has(b, &k)?)
            }
            BinOp::InstanceOf => Value::Bool(self.instance_of(a, b)?),
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                let (a, b) = (self.prim(a, false)?, self.prim(b, false)?);
                let ord = match (&a, &b) {
                    (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
                    _ => a.to_num().partial_cmp(&b.to_num()),
                };
                Value::Bool(ord.is_some_and(|o| match op {
                    BinOp::Lt => o.is_lt(),
                    BinOp::Gt => o.is_gt(),
                    BinOp::Le => o.is_le(),
                    _ => o.is_ge(),
                }))
            }
            _ => {
                let (a, b) = (self.to_number(a)?, self.to_number(b)?);
                num_op(op, a, b).unwrap_or_default()
            }
        })
    }

    fn loose_eq(&mut self, a: &Value, b: &Value) -> R<bool> {
        Ok(match (a, b) {
            (Value::Undefined | Value::Null, _) | (_, Value::Undefined | Value::Null) => a.is_nullish() && b.is_nullish(),
            (Value::Obj(_), Value::Obj(_)) => a.strict_eq(b),
            (Value::Obj(_), _) => {
                let a = self.prim(a, false)?;
                self.loose_eq(&a, b)?
            }
            (_, Value::Obj(_)) => {
                let b = self.prim(b, false)?;
                self.loose_eq(a, &b)?
            }
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Str(s), o) | (o, Value::Str(s)) => str_to_num(s) == o.to_num(),
            _ => a.to_num() == b.to_num(),
        })
    }

    /// `key in target`.
    pub fn has(&mut self, target: &Value, key: &str) -> Result<bool, JsError> {
        let Value::Obj(o) = target else {
            return Err(JsError::new("TypeError: Cannot use 'in' operator on a primitive"));
        };
        if let ObjectKind::Array(a) = &o.borrow().kind {
            if key == "length" {
                return Ok(true);
            }
            if let Some(i) = array_index(key) {
                return Ok(i < a.len());
            }
        }
        let mut cur = Some(o.clone());
        while let Some(c) = cur {
            if c.borrow().own(key).is_some() {
                return Ok(true);
            }
            cur = c.borrow().proto.clone();
        }
        Ok(target.as_host().is_some() && !matches!(self.get(target, key)?, Value::Undefined))
    }

    /// Host classes match natives carrying an own `@@hostClass` string.
    fn instance_of(&mut self, a: &Value, ctor: &Value) -> R<bool> {
        if !ctor.is_function() {
            return Err(JsError::new("TypeError: Right-hand side of 'instanceof' is not callable"));
        }
        let Value::Obj(o) = a else { return Ok(false) };
        if let Some((class, _)) = a.as_host() {
            return Ok(matches!(self.get(ctor, "@@hostClass")?, Value::Str(s) if &*s == class));
        }
        let proto = self.get(ctor, "prototype")?;
        let mut cur = o.borrow().proto.clone();
        while let Some(c) = cur {
            if matches!(&proto, Value::Obj(p) if Rc::ptr_eq(p, &c)) {
                return Ok(true);
            }
            cur = c.borrow().proto.clone();
        }
        let is = |name: &str| same(ctor, &self.global(name));
        Ok(is("Object") || (is("Array") && a.as_array().is_some()) || (is("Function") && a.is_function()))
    }
}

fn default_ctor(c: &Class, derived: bool) -> Func {
    let args = Expr::Ident(SYM_ARGUMENTS, 0);
    let stmts = if derived {
        vec![Stmt { kind: StmtKind::Expr(Expr::SuperCall(vec![Item::Spread(args)], 0)), line: 0 }]
    } else {
        Vec::new()
    };
    Func {
        name: c.display.clone(),
        self_sym: None,
        params: Vec::new(),
        rest: None,
        body: Body::Block(Block { stmts, funcs: Vec::new(), scoped: false }),
        vars: Vec::new(),
        arrow: false,
        is_async: false,
        is_gen: false,
        uses_this: true,
        uses_args: derived,
        uses_super: derived,
    }
}

fn same(a: &Value, b: &Value) -> bool {
    a.strict_eq(b)
}

fn is_generator(v: &Value) -> bool {
    matches!(v, Value::Obj(o) if matches!(o.borrow().kind, ObjectKind::Generator { .. }))
}

fn keeps_left(op: LogicOp, a: &Value) -> bool {
    match op {
        LogicOp::And => !a.truthy(),
        LogicOp::Or => a.truthy(),
        LogicOp::Nullish => !a.is_nullish(),
    }
}

/// `Some(flow)` when the enclosing loop must stop.
fn loop_exit(f: Flow, label: Option<Sym>) -> Option<Flow> {
    match f {
        Flow::Normal | Flow::Continue(None) => None,
        Flow::Continue(l) if l == label => None,
        Flow::Break(None) => Some(Flow::Normal),
        f => Some(f),
    }
}

fn at_line(mut e: JsError, line: u32) -> JsError {
    if line > 0 && !e.message.contains(" (line ") && e.message != GENERATOR_FULL {
        e.message = format!("{} (line {line})", e.message);
    }
    e
}

fn num_op(op: BinOp, a: f64, b: f64) -> Option<Value> {
    let shift = || to_i32(b) as u32 & 31;
    Some(match op {
        BinOp::Add => Value::Num(a + b),
        BinOp::Sub => Value::Num(a - b),
        BinOp::Mul => Value::Num(a * b),
        BinOp::Div => Value::Num(a / b),
        BinOp::Rem => Value::Num(a % b),
        BinOp::Pow => Value::Num(a.powf(b)),
        BinOp::Lt => Value::Bool(a < b),
        BinOp::Gt => Value::Bool(a > b),
        BinOp::Le => Value::Bool(a <= b),
        BinOp::Ge => Value::Bool(a >= b),
        BinOp::Eq | BinOp::StrictEq => Value::Bool(a == b),
        BinOp::Ne | BinOp::StrictNe => Value::Bool(a != b),
        BinOp::BitAnd => Value::Num(f64::from(to_i32(a) & to_i32(b))),
        BinOp::BitOr => Value::Num(f64::from(to_i32(a) | to_i32(b))),
        BinOp::BitXor => Value::Num(f64::from(to_i32(a) ^ to_i32(b))),
        BinOp::Shl => Value::Num(f64::from(to_i32(a).wrapping_shl(shift()))),
        BinOp::Shr => Value::Num(f64::from(to_i32(a) >> shift())),
        BinOp::UShr => Value::Num(f64::from(to_i32(a) as u32 >> shift())),
        BinOp::In | BinOp::InstanceOf => return None,
    })
}

/// Formats like `Number.prototype.toString()`.
pub fn format_number(n: f64) -> String {
    num_to_string(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> String {
        match Interp::new(5_000_000).eval_script(src) {
            Ok(v) => v.to_js_string(),
            Err(e) => format!("ERR {}", e.message),
        }
    }

    #[test]
    fn language_core() {
        for (src, want) in [
            ("let a=1; { let a=2 } a", "1"),
            ("var f=[]; for(let i=0;i<3;i++) f[i]=()=>i; ''+f[0]()+f[1]()+f[2]()", "012"),
            ("const {x,y:{z=5}={},...r}={x:1,q:2,w:3}; `${x}${z}${r.q}${r.w}`", "1523"),
            ("let [a,,b=9,...c]=[1,2,undefined,4,5]; [a,b,c]", "1,9,4,5"),
            ("((a,b=a*2,...r)=>a+b+r.length)(1,undefined,7,8)", "5"),
            ("var o={a:{b(){return this.c},c:4}}; o.a.b()+(o.z?.q.r()??1)", "5"),
            ("class A{#p=3;static s=1;get p(){return this.#p} m(){return 'A'}} class B extends A{constructor(){super();this.k=2} m(){return super.m()+'B'+this.p+this.k+B.s}} new B().m()", "AB321"),
            ("function P(n){this.n=n} P.prototype.g=function(){return this.n}; var p=new P(7); p.g()+(p instanceof P?1:0)", "8"),
            ("o: for(var i=0;i<3;i++){for(;;){if(i==1)break o;continue o}} i", "1"),
            ("var s='';for(var k in {b:1,a:2,1:0})s+=k; s", "1ba"),
            ("var r='';switch(2){case 1:r+='1';case 2:r+='2';case 3:r+='3';break;default:r+='d'} r", "23"),
            ("function* g(){let i=0;while(true)yield i++} var it=g(); it.next();it.next().value", "1"),
            ("function f(){try{return 1}finally{f.z=2}} f()+f.z", "3"),
            ("2**10+(7%4)+(5>>1)+(-1>>>31)+(~5&3)", "1032"),
            ("var a=null; a??=4; a||=5; a&&=6; a", "6"),
            ("typeof nope+typeof f1; function f1(){}", "undefinedfunction"),
            ("var o={get v(){return this._v*2},set v(x){this._v=x}}; o.v=4; o.v", "8"),
        ] {
            assert_eq!(run(src), want, "{src}");
        }
    }

    #[test]
    fn faults_are_contained() {
        assert_eq!(run("while(true){}").split(" (").next(), Some("ERR step limit exceeded"));
        assert!(run("function f(){return f()+1} f()").contains("Maximum call stack"));
        assert_eq!(run("function f(){return f()} try{f()}catch(e){'ok'}"), "undefined");
        assert_eq!(run("var m;try{null.x}catch(e){m=e.message} m"), "Cannot read properties of null (reading 'x')");
        assert_eq!(run("1;\nfoo.bar()"), "ERR ReferenceError: foo is not defined (line 2)");
        assert_eq!(run("var a={};a.b.c"), "ERR TypeError: Cannot read properties of undefined (reading 'c') (line 1)");
    }
}
