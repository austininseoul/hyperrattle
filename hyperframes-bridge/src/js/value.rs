//! Runtime values.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use super::interp::{Closure, Interp};

#[derive(Clone, Default)]
pub enum Value {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Obj(ObjRef),
}

pub type ObjRef = Rc<RefCell<Object>>;
/// `(interpreter, this, args)`.
pub type NativeFn = Rc<dyn Fn(&mut Interp, &Value, &[Value]) -> Result<Value, JsError>>;

/// Native stack bytes a script may use; leaves headroom on 2 MB threads.
pub(super) const STACK_LIMIT: usize = 1_100_000;

/// Approximate native stack position.
#[inline(always)]
pub(super) fn stack_addr() -> usize {
    let marker = 0u8;
    std::ptr::from_ref(std::hint::black_box(&marker)) as usize
}

/// A thrown JS value or an engine fault (`message` is always human readable).
#[derive(Clone, Debug)]
pub struct JsError {
    pub message: String,
    pub value: Option<Value>,
}

impl JsError {
    /// Catchable from scripts as an `Error`; a `TypeError: ` style prefix selects the error class.
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), value: None }
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

pub enum ObjectKind {
    Plain,
    Array(Vec<Value>),
    Native(NativeFn),
    /// Embedder object; property access goes to [`super::HostHooks`] first, then to `props`.
    Host { class: &'static str, id: usize },
    /// Script function or class constructor.
    Function(Rc<Closure>),
    /// Property slot holding a getter/setter pair; never escapes to scripts.
    Accessor { get: Option<Value>, set: Option<Value> },
    /// Eagerly collected generator results.
    Generator { items: Vec<Value>, pos: usize, result: Value },
}

/// Insertion-ordered property storage lives in `props`.
pub struct Object {
    pub kind: ObjectKind,
    pub props: Vec<(Rc<str>, Value)>,
    pub proto: Option<ObjRef>,
    pub meta: ObjectMeta,
}

/// Lookup acceleration and attributes; `Default` is correct for every new object.
#[derive(Default)]
pub struct ObjectMeta {
    index: Option<HashMap<Rc<str>, usize, BuildHasherDefault<Fnv>>>,
    /// All own props are non-enumerable (class prototypes).
    pub hidden: bool,
    /// Writes are ignored (`Object.freeze`).
    pub frozen: bool,
}

pub struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

const INDEX_MIN: usize = 12;

impl Object {
    pub fn new(kind: ObjectKind, proto: Option<ObjRef>) -> Self {
        Self { kind, props: Vec::new(), proto, meta: ObjectMeta::default() }
    }
    fn find(&self, key: &str) -> Option<usize> {
        if let Some(ix) = self.meta.index.as_ref().filter(|ix| ix.len() == self.props.len()) {
            match ix.get(key) {
                None => return None,
                Some(&i) if self.props.get(i).is_some_and(|p| &*p.0 == key) => return Some(i),
                Some(_) => {}
            }
        }
        self.props.iter().position(|p| &*p.0 == key)
    }
    /// Own named property (accessor slots are returned raw).
    pub fn own(&self, key: &str) -> Option<&Value> {
        self.find(key).and_then(|i| self.props.get(i)).map(|p| &p.1)
    }
    pub fn put(&mut self, key: &str, value: Value) {
        if let Some(p) = self.find(key).and_then(|i| self.props.get_mut(i)) {
            p.1 = value;
        } else {
            self.push_new(Rc::from(key), value);
        }
    }
    pub fn put_rc(&mut self, key: &Rc<str>, value: Value) {
        if let Some(p) = self.find(key).and_then(|i| self.props.get_mut(i)) {
            p.1 = value;
        } else {
            self.push_new(key.clone(), value);
        }
    }
    fn push_new(&mut self, key: Rc<str>, value: Value) {
        let at = self.props.len();
        self.props.push((key.clone(), value));
        if at + 1 < INDEX_MIN {
            return;
        }
        match &mut self.meta.index {
            Some(ix) if ix.len() == at => {
                ix.insert(key, at);
            }
            ix => *ix = Some(self.props.iter().enumerate().map(|(i, p)| (p.0.clone(), i)).collect()),
        }
    }
    pub fn remove(&mut self, key: &str) -> bool {
        let Some(i) = self.find(key) else { return false };
        self.props.remove(i);
        self.meta.index = None;
        true
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undefined => write!(f, "undefined"),
            Self::Null => write!(f, "null"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Num(n) => write!(f, "{n}"),
            Self::Str(s) => write!(f, "{s:?}"),
            Self::Obj(_) => write!(f, "[object]"),
        }
    }
}

/// ECMAScript `Number::toString` (radix 10).
pub fn num_to_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n == 0.0 {
        return "0".into();
    }
    let a = n.abs();
    if (1e-6..1e21).contains(&a) {
        return format!("{n}");
    }
    let s = format!("{n:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// ECMAScript `StringToNumber`.
pub fn str_to_num(s: &str) -> f64 {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0b", 2), ("0B", 2), ("0o", 8), ("0O", 8)] {
        if let Some(d) = t.strip_prefix(prefix) {
            if d.is_empty() {
                return f64::NAN;
            }
            let mut n = 0.0;
            for c in d.chars() {
                let Some(v) = c.to_digit(radix) else { return f64::NAN };
                n = n * f64::from(radix) + f64::from(v);
            }
            return n;
        }
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) => {
            t.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

const JOIN_DEPTH: u32 = 32;

impl Value {
    pub fn str(s: &str) -> Self {
        Self::Str(Rc::from(s))
    }
    pub fn is_nullish(&self) -> bool {
        matches!(self, Self::Undefined | Self::Null)
    }
    pub fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0 && !n.is_nan(),
            Self::Str(s) => !s.is_empty(),
            Self::Obj(_) => true,
        }
    }
    /// ECMAScript `ToNumber` (objects via `toString`-less fallback `NaN`; arrays/dates handled by `Interp`).
    pub fn to_num(&self) -> f64 {
        match self {
            Self::Undefined => f64::NAN,
            Self::Null => 0.0,
            Self::Bool(b) => f64::from(u8::from(*b)),
            Self::Num(n) => *n,
            Self::Str(s) => str_to_num(s),
            Self::Obj(o) => {
                let is_array = o.try_borrow().is_ok_and(|b| matches!(b.kind, ObjectKind::Array(_)));
                if is_array { str_to_num(&self.to_js_string()) } else { f64::NAN }
            }
        }
    }
    /// ECMAScript `ToString` for primitives; arrays join; plain objects `[object Object]`.
    pub fn to_js_string(&self) -> String {
        self.string_at(0)
    }
    fn string_at(&self, depth: u32) -> String {
        match self {
            Self::Undefined => "undefined".into(),
            Self::Null => "null".into(),
            Self::Bool(b) => b.to_string(),
            Self::Num(n) => num_to_string(*n),
            Self::Str(s) => s.to_string(),
            Self::Obj(o) => {
                let Ok(b) = o.try_borrow() else { return String::new() };
                match &b.kind {
                    ObjectKind::Array(_) if depth >= JOIN_DEPTH => String::new(),
                    ObjectKind::Array(items) => {
                        let mut out = String::new();
                        for (i, v) in items.iter().enumerate() {
                            if i > 0 {
                                out.push(',');
                            }
                            if !v.is_nullish() {
                                out.push_str(&v.string_at(depth + 1));
                            }
                        }
                        out
                    }
                    ObjectKind::Native(_) => "function () { [native code] }".into(),
                    ObjectKind::Function(c) => format!("function {}() {{ [script code] }}", c.func.name),
                    _ => "[object Object]".into(),
                }
            }
        }
    }
    pub fn is_function(&self) -> bool {
        matches!(self, Self::Obj(o)
            if o.try_borrow().is_ok_and(|b| matches!(b.kind, ObjectKind::Native(_) | ObjectKind::Function(_))))
    }
    /// Clones the elements when this is an array.
    pub fn as_array(&self) -> Option<Vec<Value>> {
        let Self::Obj(o) = self else { return None };
        match &o.try_borrow().ok()?.kind {
            ObjectKind::Array(a) => Some(a.clone()),
            _ => None,
        }
    }
    /// `(class, id)` for host objects.
    pub fn as_host(&self) -> Option<(&'static str, usize)> {
        let Self::Obj(o) = self else { return None };
        match &o.try_borrow().ok()?.kind {
            ObjectKind::Host { class, id } => Some((class, *id)),
            _ => None,
        }
    }
    pub fn strict_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Num(a), Self::Num(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Obj(a), Self::Obj(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
    pub fn type_of(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "object",
            Self::Bool(_) => "boolean",
            Self::Num(_) => "number",
            Self::Str(s) if s.starts_with("@@") && !s.starts_with("@@#") => "symbol",
            Self::Str(_) => "string",
            Self::Obj(_) if self.is_function() => "function",
            Self::Obj(_) => "object",
        }
    }
}
