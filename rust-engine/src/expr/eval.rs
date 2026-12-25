//! Sandboxed pure-Rust JavaScript / ExtendScript AST evaluator shared by `expr` and `script`.
//!
//! Features:
//! - Full JS value semantics (`Undefined`, `Null`, `Bool`, `Number`, `String`, `Array`, `Object`,
//!   closures, native functions, and callable/indexable `HostObj` handles).
//! - Optional Legacy After Effects vector array maths (`[100, 200] + [10, 20]`, `[10, 20] * 2`, etc.).
//! - Standard `Math`, `Array`, `String`, `Number`, `Object`, `JSON` methods and global helpers.
//! - Non-catchable instruction step limit and recursion depth limit so user code can never hang or crash.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use super::parser::{
    ArrayElem, ArrowBody, AssignOp, BinaryOp, CallArg, Expr, ForBinding, ForInit, LogicalOp, MemberProp, ObjectProp, Param, Pattern, Program,
    PropKey, Stmt, UnaryOp, UpdateOp, VarKind,
};

/// Evaluation configuration limits and dialect flags.
#[derive(Clone, Copy, Debug)]
pub struct EvalConfig {
    /// Maximum number of evaluation steps (statements, loop iterations, calls, ops).
    pub max_steps: usize,
    /// Maximum call stack recursion depth.
    pub max_call_depth: usize,
    /// Maximum array length allowed.
    pub max_array_len: usize,
    /// Enable Legacy After Effects vector array maths (`[a, b] + [c, d]`, `[a, b] * k`, etc.).
    pub enable_vector_math: bool,
}

impl EvalConfig {
    /// Strict sandbox limits for per-frame expressions.
    pub const fn expression_default() -> Self {
        Self { max_steps: 100_000, max_call_depth: 32, max_array_len: 16_384, enable_vector_math: true }
    }

    /// Higher limits for ExtendScript automation scripts.
    pub const fn script_default() -> Self {
        Self { max_steps: 2_000_000, max_call_depth: 64, max_array_len: 65_536, enable_vector_math: false }
    }
}

/// Evaluation error (syntax errors are handled in `parser`, non-catchable limits bypass `try/catch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvalError {
    StepLimitExceeded(usize),
    RecursionLimitExceeded(usize),
    Runtime(String),
    Thrown(String),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StepLimitExceeded(limit) => write!(f, "Execution step limit exceeded ({limit} steps)"),
            Self::RecursionLimitExceeded(limit) => write!(f, "Maximum call recursion depth exceeded ({limit})"),
            Self::Runtime(msg) => f.write_str(msg),
            Self::Thrown(msg) => write!(f, "Uncaught exception: {msg}"),
        }
    }
}

impl std::error::Error for EvalError {}

/// Mutable JS plain object preserving insertion order.
#[derive(Clone, Debug, Default)]
pub struct JsObject {
    pub keys: Vec<String>,
    pub map: HashMap<String, JsValue>,
}

impl JsObject {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&JsValue> {
        self.map.get(key)
    }

    pub fn set(&mut self, key: impl Into<String>, value: JsValue) {
        let k = key.into();
        if !self.map.contains_key(&k) {
            self.keys.push(k.clone());
        }
        self.map.insert(k, value);
    }

    pub fn remove(&mut self, key: &str) -> bool {
        if self.map.remove(key).is_some() {
            self.keys.retain(|k| k != key);
            true
        } else {
            false
        }
    }
}

/// User-defined JS function or arrow closure.
#[derive(Clone, Debug)]
pub struct JsFunction {
    pub name: Option<String>,
    pub params: Vec<Param>,
    pub body: Vec<Stmt>,
    pub is_arrow: bool,
    pub arrow_expr: Option<Expr>,
    pub env: Rc<RefCell<Env>>,
    pub captured_this: Option<JsValue>,
}

/// Reference to a host-managed object (Comp, Layer, Property, Effect, ScriptUI widget, File, etc.).
#[derive(Clone, Debug)]
pub struct HostObj {
    pub tag: &'static str,
    pub id: u64,
    pub sub_id: u64,
    pub aux: String,
    pub props: Rc<RefCell<HashMap<String, JsValue>>>,
}

impl HostObj {
    pub fn new(tag: &'static str, id: u64, sub_id: u64, aux: impl Into<String>) -> Self {
        Self { tag, id, sub_id, aux: aux.into(), props: Rc::new(RefCell::new(HashMap::new())) }
    }

    pub fn set_prop(&self, key: impl Into<String>, val: JsValue) {
        self.props.borrow_mut().insert(key.into(), val);
    }

    pub fn get_prop(&self, key: &str) -> Option<JsValue> {
        self.props.borrow().get(key).cloned()
    }
}

/// Native function handle dispatched to [`HostBridge::call_native`] or built-in stdlib.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeFn {
    pub id: u32,
    pub name: String,
    pub is_host: bool,
}

/// Runtime JavaScript value.
#[derive(Clone, Debug)]
pub enum JsValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Rc<RefCell<Vec<JsValue>>>),
    Object(Rc<RefCell<JsObject>>),
    Function(Rc<JsFunction>),
    NativeFn(NativeFn),
    Host(HostObj),
}

impl JsValue {
    pub fn array(items: Vec<JsValue>) -> Self {
        Self::Array(Rc::new(RefCell::new(items)))
    }

    pub fn object(obj: JsObject) -> Self {
        Self::Object(Rc::new(RefCell::new(obj)))
    }

    pub fn empty_object() -> Self {
        Self::object(JsObject::new())
    }

    pub fn host_fn(id: u32, name: impl Into<String>) -> Self {
        Self::NativeFn(NativeFn { id, name: name.into(), is_host: true })
    }

    pub fn std_fn(id: u32, name: impl Into<String>) -> Self {
        Self::NativeFn(NativeFn { id, name: name.into(), is_host: false })
    }

    pub fn from_f64_slice(vals: &[f64]) -> Self {
        Self::array(vals.iter().map(|&v| Self::Number(v)).collect())
    }

    /// Converts a `serde_json::Value` into a native `JsValue`.
    pub fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(*b),
            serde_json::Value::Number(n) => Self::Number(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(s) => Self::String(s.clone()),
            serde_json::Value::Array(arr) => Self::array(arr.iter().map(Self::from_json).collect()),
            serde_json::Value::Object(map) => {
                let mut obj = JsObject::new();
                for (k, val) in map {
                    obj.set(k.clone(), Self::from_json(val));
                }
                Self::object(obj)
            }
        }
    }

    /// Converts a `JsValue` into a `serde_json::Value` (with recursion depth guard).
    pub fn to_json(&self) -> serde_json::Value {
        self.to_json_depth(0)
    }

    fn to_json_depth(&self, depth: usize) -> serde_json::Value {
        if depth > 32 {
            return serde_json::Value::Null;
        }
        match self {
            Self::Undefined | Self::Null => serde_json::Value::Null,
            Self::Bool(b) => serde_json::Value::Bool(*b),
            Self::Number(n) => serde_json::Number::from_f64(*n).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null),
            Self::String(s) => serde_json::Value::String(s.clone()),
            Self::Array(arr) => serde_json::Value::Array(arr.borrow().iter().map(|v| v.to_json_depth(depth + 1)).collect()),
            Self::Object(obj) => {
                let b = obj.borrow();
                let mut m = serde_json::Map::new();
                for k in &b.keys {
                    if let Some(v) = b.map.get(k)
                        && !matches!(v, Self::Undefined | Self::Function(_) | Self::NativeFn(_))
                    {
                        m.insert(k.clone(), v.to_json_depth(depth + 1));
                    }
                }
                serde_json::Value::Object(m)
            }
            Self::Host(h) => serde_json::json!({ "__host": h.tag, "id": h.id, "sub_id": h.sub_id, "aux": h.aux }),
            Self::Function(_) | Self::NativeFn(_) => serde_json::Value::Null,
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::String(s) => !s.is_empty(),
            Self::Array(_) | Self::Object(_) | Self::Function(_) | Self::NativeFn(_) | Self::Host(_) => true,
        }
    }

    pub fn to_number(&self) -> f64 {
        match self {
            Self::Undefined => f64::NAN,
            Self::Null => 0.0,
            Self::Bool(b) => if *b { 1.0 } else { 0.0 },
            Self::Number(n) => *n,
            Self::String(s) => {
                let t = s.trim();
                if t.is_empty() {
                    0.0
                } else if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    u64::from_str_radix(hex, 16).map(|v| v as f64).unwrap_or(f64::NAN)
                } else {
                    t.parse::<f64>().unwrap_or(f64::NAN)
                }
            }
            Self::Array(arr) => {
                let b = arr.borrow();
                if b.is_empty() {
                    0.0
                } else if b.len() == 1 {
                    b[0].to_number()
                } else {
                    f64::NAN
                }
            }
            _ => f64::NAN,
        }
    }

    pub fn to_js_string(&self) -> String {
        match self {
            Self::Undefined => "undefined".to_string(),
            Self::Null => "null".to_string(),
            Self::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Self::Number(n) => format_js_number(*n),
            Self::String(s) => s.clone(),
            Self::Array(arr) => arr.borrow().iter().map(|v| match v {
                Self::Undefined | Self::Null => String::new(),
                other => other.to_js_string(),
            }).collect::<Vec<_>>().join(","),
            Self::Object(obj) => {
                if let Some(Self::String(msg)) = obj.borrow().get("message")
                    && let Some(Self::String(name)) = obj.borrow().get("name")
                {
                    return format!("{name}: {msg}");
                }
                "[object Object]".to_string()
            }
            Self::Function(f) => format!("[Function: {}]", f.name.as_deref().unwrap_or("anonymous")),
            Self::NativeFn(n) => format!("[Function: {}]", n.name),
            Self::Host(h) => format!("[object {}]", h.tag),
        }
    }

    pub fn type_of(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "object",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Function(_) | Self::NativeFn(_) => "function",
            Self::Array(_) | Self::Object(_) | Self::Host(_) => "object",
        }
    }

    /// Extracts a numeric vector if `self` is a `Number` (1-element) or numeric `Array`.
    pub fn as_num_vec(&self) -> Option<Vec<f64>> {
        match self {
            Self::Number(n) => Some(vec![*n]),
            Self::Array(arr) => {
                let b = arr.borrow();
                let mut out = Vec::with_capacity(b.len());
                for elem in b.iter() {
                    match elem {
                        Self::Number(n) => out.push(*n),
                        Self::Bool(v) => out.push(if *v { 1.0 } else { 0.0 }),
                        _ => return None,
                    }
                }
                Some(out)
            }
            _ => None,
        }
    }

    pub fn is_numeric_array(&self) -> bool {
        match self {
            Self::Array(arr) => {
                let b = arr.borrow();
                !b.is_empty() && b.iter().all(|v| matches!(v, Self::Number(_)))
            }
            _ => false,
        }
    }
}

pub fn format_js_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".to_string()
    } else if n.is_infinite() {
        if n.is_sign_positive() { "Infinity".to_string() } else { "-Infinity".to_string() }
    } else if n == 0.0 {
        "0".to_string()
    } else if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Lexical scope environment.
#[derive(Clone, Debug)]
pub struct Env {
    pub bindings: HashMap<String, (JsValue, bool)>, // (value, is_const)
    pub parent: Option<Rc<RefCell<Env>>>,
    pub is_function_scope: bool,
}

impl Env {
    pub fn new_root() -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self { bindings: HashMap::new(), parent: None, is_function_scope: true }))
    }

    pub fn child(parent: Rc<RefCell<Self>>, is_function_scope: bool) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self { bindings: HashMap::new(), parent: Some(parent), is_function_scope }))
    }

    pub fn define(&mut self, name: impl Into<String>, value: JsValue, is_const: bool) {
        self.bindings.insert(name.into(), (value, is_const));
    }

    pub fn define_var(env: &Rc<RefCell<Self>>, name: impl Into<String>, value: JsValue) {
        let mut cur = Rc::clone(env);
        loop {
            if cur.borrow().is_function_scope || cur.borrow().parent.is_none() {
                cur.borrow_mut().bindings.insert(name.into(), (value, false));
                return;
            }
            let next = cur.borrow().parent.clone().unwrap();
            cur = next;
        }
    }

    pub fn get(env: &Rc<RefCell<Self>>, name: &str) -> Option<JsValue> {
        let mut cur = Some(Rc::clone(env));
        while let Some(e) = cur {
            let b = e.borrow();
            if let Some((v, _)) = b.bindings.get(name) {
                return Some(v.clone());
            }
            cur = b.parent.clone();
        }
        None
    }

    pub fn assign(env: &Rc<RefCell<Self>>, name: &str, value: JsValue) -> Result<(), EvalError> {
        let mut cur = Some(Rc::clone(env));
        while let Some(e) = cur {
            let has = e.borrow().bindings.contains_key(name);
            if has {
                let mut b = e.borrow_mut();
                if let Some((slot, is_const)) = b.bindings.get_mut(name) {
                    if *is_const {
                        return Err(EvalError::Runtime(format!("Assignment to constant variable '{name}'")));
                    }
                    *slot = value;
                    return Ok(());
                }
            }
            let parent = e.borrow().parent.clone();
            if parent.is_none() {
                // Sloppy-mode implicit global assignment (standard in AE expressions & ExtendScript).
                e.borrow_mut().bindings.insert(name.to_string(), (value, false));
                return Ok(());
            }
            cur = parent;
        }
        Ok(())
    }
}

/// Host extension bridge implemented by the Expression Engine (`expr::builtins`) and ExtendScript Engine (`script::runtime`).
pub trait HostBridge {
    fn get_global(&mut self, _name: &str) -> Option<JsValue> {
        None
    }

    fn call_native(&mut self, _eval: &mut Evaluator, _fn_id: u32, _this_val: &JsValue, _args: &[JsValue]) -> Result<JsValue, EvalError> {
        Err(EvalError::Runtime("Unknown host native function".to_string()))
    }

    fn get_host_prop(&mut self, _eval: &mut Evaluator, _obj: &HostObj, _key: &str) -> Result<Option<JsValue>, EvalError> {
        Ok(None)
    }

    fn set_host_prop(&mut self, _eval: &mut Evaluator, _obj: &HostObj, _key: &str, _value: JsValue) -> Result<bool, EvalError> {
        Ok(false)
    }

    fn call_host_obj(&mut self, _eval: &mut Evaluator, obj: &HostObj, _args: &[JsValue], _is_new: bool) -> Result<JsValue, EvalError> {
        Err(EvalError::Runtime(format!("Object '{}' is not callable", obj.tag)))
    }

    fn call_host_method(
        &mut self,
        _eval: &mut Evaluator,
        _obj: &HostObj,
        _method: &str,
        _args: &[JsValue],
    ) -> Result<Option<JsValue>, EvalError> {
        Ok(None)
    }

    fn coerce_host_value(&mut self, _obj: &HostObj) -> Option<JsValue> {
        None
    }

    fn host_keys(&mut self, _obj: &HostObj) -> Vec<String> {
        Vec::new()
    }
}

/// Empty host bridge useful for pure JS evaluation tests.
pub struct NullHost;
impl HostBridge for NullHost {}

#[derive(Clone, Debug)]
enum ControlFlow {
    Normal(JsValue),
    Return(JsValue),
    Break,
    Continue,
    Throw(JsValue),
}

// Built-in standard library native function IDs.
const STD_PARSE_INT: u32 = 1;
const STD_PARSE_FLOAT: u32 = 2;
const STD_IS_NAN: u32 = 3;
const STD_IS_FINITE: u32 = 4;
const STD_NUMBER: u32 = 5;
const STD_STRING: u32 = 6;
const STD_BOOLEAN: u32 = 7;
const STD_ARRAY: u32 = 8;
const STD_OBJECT: u32 = 9;
const STD_ERROR: u32 = 10;
const STD_MATH_ABS: u32 = 20;
const STD_MATH_ACOS: u32 = 21;
const STD_MATH_ACOSH: u32 = 22;
const STD_MATH_ASIN: u32 = 23;
const STD_MATH_ASINH: u32 = 24;
const STD_MATH_ATAN: u32 = 25;
const STD_MATH_ATAN2: u32 = 26;
const STD_MATH_ATANH: u32 = 27;
const STD_MATH_CBRT: u32 = 28;
const STD_MATH_CEIL: u32 = 29;
const STD_MATH_COS: u32 = 30;
const STD_MATH_COSH: u32 = 31;
const STD_MATH_EXP: u32 = 32;
const STD_MATH_EXPM1: u32 = 33;
const STD_MATH_FLOOR: u32 = 34;
const STD_MATH_HYPOT: u32 = 35;
const STD_MATH_LOG: u32 = 36;
const STD_MATH_LOG10: u32 = 37;
const STD_MATH_LOG1P: u32 = 38;
const STD_MATH_LOG2: u32 = 39;
const STD_MATH_MAX: u32 = 40;
const STD_MATH_MIN: u32 = 41;
const STD_MATH_POW: u32 = 42;
const STD_MATH_RANDOM: u32 = 43;
const STD_MATH_ROUND: u32 = 44;
const STD_MATH_SIGN: u32 = 45;
const STD_MATH_SIN: u32 = 46;
const STD_MATH_SINH: u32 = 47;
const STD_MATH_SQRT: u32 = 48;
const STD_MATH_TAN: u32 = 49;
const STD_MATH_TANH: u32 = 50;
const STD_MATH_TRUNC: u32 = 51;
const STD_JSON_PARSE: u32 = 60;
const STD_JSON_STRINGIFY: u32 = 61;
const STD_ARRAY_IS_ARRAY: u32 = 70;
const STD_ARRAY_FROM: u32 = 71;
const STD_OBJECT_KEYS: u32 = 80;
const STD_OBJECT_VALUES: u32 = 81;
const STD_OBJECT_ENTRIES: u32 = 82;
const STD_OBJECT_ASSIGN: u32 = 83;
const STD_OBJECT_FREEZE: u32 = 84;
const STD_STRING_FROM_CHAR_CODE: u32 = 90;
const STD_NUMBER_IS_NAN: u32 = 95;
const STD_NUMBER_IS_FINITE: u32 = 96;
const STD_NUMBER_IS_INTEGER: u32 = 97;

/// Sandboxed JS / ExtendScript AST evaluator.
pub struct Evaluator {
    pub config: EvalConfig,
    pub global_env: Rc<RefCell<Env>>,
    steps: usize,
    call_depth: usize,
    rng_state: u64,
}

impl Evaluator {
    pub fn new(config: EvalConfig) -> Self {
        let global_env = Env::new_root();
        let mut eval = Self { config, global_env, steps: 0, call_depth: 0, rng_state: 0x9E37_79B9_7F4A_7C15 };
        eval.install_stdlib();
        eval
    }

    pub fn set_rng_seed(&mut self, seed: u64) {
        self.rng_state = if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed };
    }

    pub fn define_global(&self, name: impl Into<String>, value: JsValue) {
        self.global_env.borrow_mut().define(name, value, false);
    }

    pub fn steps_used(&self) -> usize {
        self.steps
    }

    fn tick(&mut self) -> Result<(), EvalError> {
        self.steps += 1;
        if self.steps > self.config.max_steps {
            return Err(EvalError::StepLimitExceeded(self.config.max_steps));
        }
        Ok(())
    }

    fn next_rand(&mut self) -> f64 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        ((x >> 11) as f64) / ((1_u64 << 53) as f64)
    }

    fn install_stdlib(&mut self) {
        self.define_global("undefined", JsValue::Undefined);
        self.define_global("NaN", JsValue::Number(f64::NAN));
        self.define_global("Infinity", JsValue::Number(f64::INFINITY));
        self.define_global("parseInt", JsValue::std_fn(STD_PARSE_INT, "parseInt"));
        self.define_global("parseFloat", JsValue::std_fn(STD_PARSE_FLOAT, "parseFloat"));
        self.define_global("isNaN", JsValue::std_fn(STD_IS_NAN, "isNaN"));
        self.define_global("isFinite", JsValue::std_fn(STD_IS_FINITE, "isFinite"));
        self.define_global("Number", JsValue::std_fn(STD_NUMBER, "Number"));
        self.define_global("String", JsValue::std_fn(STD_STRING, "String"));
        self.define_global("Boolean", JsValue::std_fn(STD_BOOLEAN, "Boolean"));
        self.define_global("Array", JsValue::std_fn(STD_ARRAY, "Array"));
        self.define_global("Object", JsValue::std_fn(STD_OBJECT, "Object"));
        self.define_global("Error", JsValue::std_fn(STD_ERROR, "Error"));
        self.define_global("TypeError", JsValue::std_fn(STD_ERROR, "TypeError"));
        self.define_global("RangeError", JsValue::std_fn(STD_ERROR, "RangeError"));

        // Math object
        let mut math = JsObject::new();
        math.set("PI", JsValue::Number(std::f64::consts::PI));
        math.set("E", JsValue::Number(std::f64::consts::E));
        math.set("LN2", JsValue::Number(std::f64::consts::LN_2));
        math.set("LN10", JsValue::Number(std::f64::consts::LN_10));
        math.set("LOG2E", JsValue::Number(std::f64::consts::LOG2_E));
        math.set("LOG10E", JsValue::Number(std::f64::consts::LOG10_E));
        math.set("SQRT2", JsValue::Number(std::f64::consts::SQRT_2));
        math.set("SQRT1_2", JsValue::Number(std::f64::consts::FRAC_1_SQRT_2));
        for (name, id) in [
            ("abs", STD_MATH_ABS),
            ("acos", STD_MATH_ACOS),
            ("acosh", STD_MATH_ACOSH),
            ("asin", STD_MATH_ASIN),
            ("asinh", STD_MATH_ASINH),
            ("atan", STD_MATH_ATAN),
            ("atan2", STD_MATH_ATAN2),
            ("atanh", STD_MATH_ATANH),
            ("cbrt", STD_MATH_CBRT),
            ("ceil", STD_MATH_CEIL),
            ("cos", STD_MATH_COS),
            ("cosh", STD_MATH_COSH),
            ("exp", STD_MATH_EXP),
            ("expm1", STD_MATH_EXPM1),
            ("floor", STD_MATH_FLOOR),
            ("hypot", STD_MATH_HYPOT),
            ("log", STD_MATH_LOG),
            ("log10", STD_MATH_LOG10),
            ("log1p", STD_MATH_LOG1P),
            ("log2", STD_MATH_LOG2),
            ("max", STD_MATH_MAX),
            ("min", STD_MATH_MIN),
            ("pow", STD_MATH_POW),
            ("random", STD_MATH_RANDOM),
            ("round", STD_MATH_ROUND),
            ("sign", STD_MATH_SIGN),
            ("sin", STD_MATH_SIN),
            ("sinh", STD_MATH_SINH),
            ("sqrt", STD_MATH_SQRT),
            ("tan", STD_MATH_TAN),
            ("tanh", STD_MATH_TANH),
            ("trunc", STD_MATH_TRUNC),
        ] {
            math.set(name, JsValue::std_fn(id, name));
        }
        self.define_global("Math", JsValue::object(math));

        // JSON object
        let mut json = JsObject::new();
        json.set("parse", JsValue::std_fn(STD_JSON_PARSE, "parse"));
        json.set("stringify", JsValue::std_fn(STD_JSON_STRINGIFY, "stringify"));
        self.define_global("JSON", JsValue::object(json));
    }

    /// Executes a parsed [`Program`] in the global environment, returning the completion value.
    pub fn exec_program(&mut self, program: &Program, host: &mut dyn HostBridge) -> Result<JsValue, EvalError> {
        let env = Rc::clone(&self.global_env);
        self.hoist_decls(&program.stmts, &env);
        let mut last = JsValue::Undefined;
        for stmt in &program.stmts {
            match self.exec_stmt(stmt, &env, &JsValue::Undefined, host)? {
                ControlFlow::Normal(v) => {
                    if !matches!(stmt, Stmt::VarDecl { .. } | Stmt::FunctionDecl { .. } | Stmt::Empty) {
                        last = v;
                    }
                }
                ControlFlow::Return(v) => return Ok(v),
                ControlFlow::Throw(v) => return Err(EvalError::Thrown(v.to_js_string())),
                ControlFlow::Break | ControlFlow::Continue => {
                    return Err(EvalError::Runtime("Illegal break/continue outside loop".to_string()));
                }
            }
        }
        Ok(last)
    }

    /// Invokes any callable `JsValue` (user closure, native fn, or callable host object).
    pub fn invoke_value(
        &mut self,
        callee: &JsValue,
        this_val: &JsValue,
        args: &[JsValue],
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        self.tick()?;
        self.call_depth += 1;
        if self.call_depth > self.config.max_call_depth {
            self.call_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded(self.config.max_call_depth));
        }
        let result = match callee {
            JsValue::Function(func) => self.call_js_function(func, this_val, args, host),
            JsValue::NativeFn(nf) => {
                if nf.is_host {
                    host.call_native(self, nf.id, this_val, args)
                } else {
                    self.call_std_fn(nf.id, args, host)
                }
            }
            JsValue::Host(h) => host.call_host_obj(self, h, args, false),
            other => Err(EvalError::Runtime(format!("Value of type '{}' is not a function", other.type_of()))),
        };
        self.call_depth = self.call_depth.saturating_sub(1);
        result
    }

    fn hoist_decls(&self, stmts: &[Stmt], env: &Rc<RefCell<Env>>) {
        for stmt in stmts {
            if let Stmt::FunctionDecl { name, params, body } = stmt {
                let func = Rc::new(JsFunction {
                    name: Some(name.clone()),
                    params: params.clone(),
                    body: body.clone(),
                    is_arrow: false,
                    arrow_expr: None,
                    env: Rc::clone(env),
                    captured_this: None,
                });
                env.borrow_mut().define(name.clone(), JsValue::Function(func), false);
            }
        }
    }

    fn exec_block_stmts(
        &mut self,
        stmts: &[Stmt],
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<ControlFlow, EvalError> {
        self.hoist_decls(stmts, env);
        let mut last = JsValue::Undefined;
        for stmt in stmts {
            match self.exec_stmt(stmt, env, this_val, host)? {
                ControlFlow::Normal(v) => {
                    if !matches!(stmt, Stmt::VarDecl { .. } | Stmt::FunctionDecl { .. } | Stmt::Empty) {
                        last = v;
                    }
                }
                other => return Ok(other),
            }
        }
        Ok(ControlFlow::Normal(last))
    }

    fn exec_stmt(
        &mut self,
        stmt: &Stmt,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<ControlFlow, EvalError> {
        self.tick()?;
        match stmt {
            Stmt::Empty => Ok(ControlFlow::Normal(JsValue::Undefined)),
            Stmt::Expr(expr) => Ok(ControlFlow::Normal(self.eval_expr(expr, env, this_val, host)?)),
            Stmt::Block(stmts) => {
                let child = Env::child(Rc::clone(env), false);
                self.exec_block_stmts(stmts, &child, this_val, host)
            }
            Stmt::VarDecl { kind, decls } => {
                for (pat, init) in decls {
                    let val = if let Some(e) = init { self.eval_expr(e, env, this_val, host)? } else { JsValue::Undefined };
                    self.bind_pattern(pat, val, *kind, env, host)?;
                }
                Ok(ControlFlow::Normal(JsValue::Undefined))
            }
            Stmt::FunctionDecl { name, params, body } => {
                let func = Rc::new(JsFunction {
                    name: Some(name.clone()),
                    params: params.clone(),
                    body: body.clone(),
                    is_arrow: false,
                    arrow_expr: None,
                    env: Rc::clone(env),
                    captured_this: None,
                });
                env.borrow_mut().define(name.clone(), JsValue::Function(func), false);
                Ok(ControlFlow::Normal(JsValue::Undefined))
            }
            Stmt::If { cond, then_branch, else_branch } => {
                let c = self.eval_expr(cond, env, this_val, host)?;
                let c = self.coerce_if_host(c, host);
                if c.is_truthy() {
                    self.exec_stmt(then_branch, env, this_val, host)
                } else if let Some(eb) = else_branch {
                    self.exec_stmt(eb, env, this_val, host)
                } else {
                    Ok(ControlFlow::Normal(JsValue::Undefined))
                }
            }
            Stmt::While { cond, body } => {
                let mut last = JsValue::Undefined;
                loop {
                    self.tick()?;
                    let c = self.eval_expr(cond, env, this_val, host)?;
                    if !self.coerce_if_host(c, host).is_truthy() {
                        break;
                    }
                    match self.exec_stmt(body, env, this_val, host)? {
                        ControlFlow::Normal(v) => last = v,
                        ControlFlow::Continue => continue,
                        ControlFlow::Break => break,
                        other => return Ok(other),
                    }
                }
                Ok(ControlFlow::Normal(last))
            }
            Stmt::DoWhile { body, cond } => {
                let mut last = JsValue::Undefined;
                loop {
                    self.tick()?;
                    match self.exec_stmt(body, env, this_val, host)? {
                        ControlFlow::Normal(v) => last = v,
                        ControlFlow::Continue => {}
                        ControlFlow::Break => break,
                        other => return Ok(other),
                    }
                    let c = self.eval_expr(cond, env, this_val, host)?;
                    if !self.coerce_if_host(c, host).is_truthy() {
                        break;
                    }
                }
                Ok(ControlFlow::Normal(last))
            }
            Stmt::For { init, cond, update, body } => {
                let loop_env = Env::child(Rc::clone(env), false);
                if let Some(init_node) = init {
                    match init_node.as_ref() {
                        ForInit::VarDecl { kind, decls } => {
                            for (pat, init_e) in decls {
                                let v = if let Some(e) = init_e { self.eval_expr(e, &loop_env, this_val, host)? } else { JsValue::Undefined };
                                self.bind_pattern(pat, v, *kind, &loop_env, host)?;
                            }
                        }
                        ForInit::Expr(e) => {
                            self.eval_expr(e, &loop_env, this_val, host)?;
                        }
                    }
                }
                let mut last = JsValue::Undefined;
                loop {
                    self.tick()?;
                    if let Some(c_expr) = cond {
                        let c = self.eval_expr(c_expr, &loop_env, this_val, host)?;
                        if !self.coerce_if_host(c, host).is_truthy() {
                            break;
                        }
                    }
                    match self.exec_stmt(body, &loop_env, this_val, host)? {
                        ControlFlow::Normal(v) => last = v,
                        ControlFlow::Continue => {}
                        ControlFlow::Break => break,
                        other => return Ok(other),
                    }
                    if let Some(u_expr) = update {
                        self.eval_expr(u_expr, &loop_env, this_val, host)?;
                    }
                }
                Ok(ControlFlow::Normal(last))
            }
            Stmt::ForIn { binding, object, body } => {
                let obj_val = self.eval_expr(object, env, this_val, host)?;
                let keys = self.collect_keys(&obj_val, host);
                let mut last = JsValue::Undefined;
                for key in keys {
                    self.tick()?;
                    let iter_env = Env::child(Rc::clone(env), false);
                    let kv = JsValue::String(key);
                    match binding {
                        ForBinding::VarDecl { kind, pattern } => self.bind_pattern(pattern, kv, *kind, &iter_env, host)?,
                        ForBinding::Target(target) => {
                            self.assign_target(target, AssignOp::Assign, kv, &iter_env, this_val, host)?;
                        }
                    }
                    match self.exec_stmt(body, &iter_env, this_val, host)? {
                        ControlFlow::Normal(v) => last = v,
                        ControlFlow::Continue => continue,
                        ControlFlow::Break => break,
                        other => return Ok(other),
                    }
                }
                Ok(ControlFlow::Normal(last))
            }
            Stmt::ForOf { binding, iterable, body } => {
                let iter_val = self.eval_expr(iterable, env, this_val, host)?;
                let items: Vec<JsValue> = match iter_val {
                    JsValue::Array(arr) => arr.borrow().clone(),
                    JsValue::String(s) => s.chars().map(|c| JsValue::String(c.to_string())).collect(),
                    _ => Vec::new(),
                };
                let mut last = JsValue::Undefined;
                for item in items {
                    self.tick()?;
                    let iter_env = Env::child(Rc::clone(env), false);
                    match binding {
                        ForBinding::VarDecl { kind, pattern } => self.bind_pattern(pattern, item, *kind, &iter_env, host)?,
                        ForBinding::Target(target) => {
                            self.assign_target(target, AssignOp::Assign, item, &iter_env, this_val, host)?;
                        }
                    }
                    match self.exec_stmt(body, &iter_env, this_val, host)? {
                        ControlFlow::Normal(v) => last = v,
                        ControlFlow::Continue => continue,
                        ControlFlow::Break => break,
                        other => return Ok(other),
                    }
                }
                Ok(ControlFlow::Normal(last))
            }
            Stmt::Switch { discriminant, cases } => {
                let disc = self.eval_expr(discriminant, env, this_val, host)?;
                let disc = self.coerce_if_host(disc, host);
                let mut matched_idx = None;
                let mut default_idx = None;
                for (i, c) in cases.iter().enumerate() {
                    if let Some(test_e) = &c.test {
                        let tv = self.eval_expr(test_e, env, this_val, host)?;
                        let tv = self.coerce_if_host(tv, host);
                        if strict_eq(&disc, &tv) {
                            matched_idx = Some(i);
                            break;
                        }
                    } else {
                        default_idx = Some(i);
                    }
                }
                let start = matched_idx.or(default_idx);
                let mut last = JsValue::Undefined;
                if let Some(start_i) = start {
                    let sw_env = Env::child(Rc::clone(env), false);
                    for c in &cases[start_i..] {
                        for s in &c.consequent {
                            match self.exec_stmt(s, &sw_env, this_val, host)? {
                                ControlFlow::Normal(v) => last = v,
                                ControlFlow::Break => return Ok(ControlFlow::Normal(last)),
                                other => return Ok(other),
                            }
                        }
                    }
                }
                Ok(ControlFlow::Normal(last))
            }
            Stmt::Return(expr) => {
                let v = if let Some(e) = expr { self.eval_expr(e, env, this_val, host)? } else { JsValue::Undefined };
                Ok(ControlFlow::Return(v))
            }
            Stmt::Break => Ok(ControlFlow::Break),
            Stmt::Continue => Ok(ControlFlow::Continue),
            Stmt::Throw(expr) => {
                let v = self.eval_expr(expr, env, this_val, host)?;
                Ok(ControlFlow::Throw(v))
            }
            Stmt::Try { try_block, catch_param, catch_block, finally_block } => {
                let try_env = Env::child(Rc::clone(env), false);
                let try_res = self.exec_block_stmts(try_block, &try_env, this_val, host);
                let mut flow = match try_res {
                    Ok(ControlFlow::Throw(thrown)) => {
                        if let Some(cb) = catch_block {
                            let catch_env = Env::child(Rc::clone(env), false);
                            if let Some(pat) = catch_param {
                                self.bind_pattern(pat, thrown, VarKind::Let, &catch_env, host)?;
                            }
                            self.exec_block_stmts(cb, &catch_env, this_val, host)?
                        } else {
                            ControlFlow::Throw(thrown)
                        }
                    }
                    Ok(other) => other,
                    Err(EvalError::Runtime(msg)) | Err(EvalError::Thrown(msg)) => {
                        if let Some(cb) = catch_block {
                            let catch_env = Env::child(Rc::clone(env), false);
                            if let Some(pat) = catch_param {
                                let err_obj = make_error_object("Error", &msg);
                                self.bind_pattern(pat, err_obj, VarKind::Let, &catch_env, host)?;
                            }
                            self.exec_block_stmts(cb, &catch_env, this_val, host)?
                        } else {
                            return Err(EvalError::Runtime(msg));
                        }
                    }
                    // Step and recursion limits are NEVER catchable!
                    Err(limit_err) => return Err(limit_err),
                };

                if let Some(fb) = finally_block {
                    let fin_env = Env::child(Rc::clone(env), false);
                    let fin_flow = self.exec_block_stmts(fb, &fin_env, this_val, host)?;
                    if !matches!(fin_flow, ControlFlow::Normal(_)) {
                        flow = fin_flow;
                    }
                }
                Ok(flow)
            }
        }
    }

    fn bind_pattern(
        &mut self,
        pat: &Pattern,
        val: JsValue,
        kind: VarKind,
        env: &Rc<RefCell<Env>>,
        host: &mut dyn HostBridge,
    ) -> Result<(), EvalError> {
        let is_const = kind == VarKind::Const;
        match pat {
            Pattern::Ident(name) => {
                if kind == VarKind::Var {
                    Env::define_var(env, name.clone(), val);
                } else {
                    env.borrow_mut().define(name.clone(), val, is_const);
                }
            }
            Pattern::Array(elems, rest) => {
                let coerced = self.coerce_if_host(val, host);
                let items: Vec<JsValue> = match coerced {
                    JsValue::Array(arr) => arr.borrow().clone(),
                    _ => Vec::new(),
                };
                for (i, slot) in elems.iter().enumerate() {
                    if let Some(sub_pat) = slot {
                        let v = items.get(i).cloned().unwrap_or(JsValue::Undefined);
                        self.bind_pattern(sub_pat, v, kind, env, host)?;
                    }
                }
                if let Some(rest_pat) = rest {
                    let tail = if elems.len() < items.len() { items[elems.len()..].to_vec() } else { Vec::new() };
                    self.bind_pattern(rest_pat, JsValue::array(tail), kind, env, host)?;
                }
            }
            Pattern::Object(props, rest) => {
                let mut used = Vec::new();
                for (key, sub_pat) in props {
                    used.push(key.as_str());
                    let v = self.get_property(&val, key, host)?;
                    self.bind_pattern(sub_pat, v, kind, env, host)?;
                }
                if let Some(rest_name) = rest {
                    let mut rest_obj = JsObject::new();
                    for k in self.collect_keys(&val, host) {
                        if !used.contains(&k.as_str()) {
                            let v = self.get_property(&val, &k, host)?;
                            rest_obj.set(k, v);
                        }
                    }
                    let rv = JsValue::object(rest_obj);
                    if kind == VarKind::Var {
                        Env::define_var(env, rest_name.clone(), rv);
                    } else {
                        env.borrow_mut().define(rest_name.clone(), rv, is_const);
                    }
                }
            }
        }
        Ok(())
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        self.tick()?;
        match expr {
            Expr::Number(n) => Ok(JsValue::Number(*n)),
            Expr::String(s) => Ok(JsValue::String(s.clone())),
            Expr::Regex(pat, flags) => {
                let mut obj = JsObject::new();
                obj.set("__regex__", JsValue::String(pat.clone()));
                obj.set("__flags__", JsValue::String(flags.clone()));
                obj.set("source", JsValue::String(pat.clone()));
                obj.set("flags", JsValue::String(flags.clone()));
                Ok(JsValue::object(obj))
            }
            Expr::Bool(b) => Ok(JsValue::Bool(*b)),
            Expr::Null => Ok(JsValue::Null),
            Expr::This => Ok(this_val.clone()),
            Expr::Ident(name) => {
                if let Some(v) = Env::get(env, name) {
                    Ok(v)
                } else if let Some(v) = host.get_global(name) {
                    Ok(v)
                } else {
                    Err(EvalError::Runtime(format!("ReferenceError: '{name}' is not defined")))
                }
            }
            Expr::Template { quasis, exprs } => {
                let mut out = String::new();
                for (i, q) in quasis.iter().enumerate() {
                    out.push_str(q);
                    if let Some(e) = exprs.get(i) {
                        let v = self.eval_expr(e, env, this_val, host)?;
                        let v = self.coerce_if_host(v, host);
                        out.push_str(&v.to_js_string());
                    }
                }
                Ok(JsValue::String(out))
            }
            Expr::Array(elems) => {
                let mut items = Vec::with_capacity(elems.len());
                for elem in elems {
                    match elem {
                        ArrayElem::Expr(e) => items.push(self.eval_expr(e, env, this_val, host)?),
                        ArrayElem::Hole => items.push(JsValue::Undefined),
                        ArrayElem::Spread(e) => {
                            let v = self.eval_expr(e, env, this_val, host)?;
                            let v = self.coerce_if_host(v, host);
                            if let JsValue::Array(arr) = v {
                                items.extend(arr.borrow().iter().cloned());
                            } else if let JsValue::String(s) = v {
                                items.extend(s.chars().map(|c| JsValue::String(c.to_string())));
                            }
                        }
                    }
                    if items.len() > self.config.max_array_len {
                        return Err(EvalError::Runtime(format!("Array exceeds max length {}", self.config.max_array_len)));
                    }
                }
                Ok(JsValue::array(items))
            }
            Expr::Object(props) => {
                let mut obj = JsObject::new();
                for prop in props {
                    match prop {
                        ObjectProp::KeyValue { key, value } => {
                            let k = match key {
                                PropKey::Static(s) => s.clone(),
                                PropKey::Computed(ke) => {
                                    let kv = self.eval_expr(ke, env, this_val, host)?;
                                    self.coerce_if_host(kv, host).to_js_string()
                                }
                            };
                            let v = self.eval_expr(value, env, this_val, host)?;
                            obj.set(k, v);
                        }
                        ObjectProp::Spread(e) => {
                            let v = self.eval_expr(e, env, this_val, host)?;
                            for k in self.collect_keys(&v, host) {
                                let pv = self.get_property(&v, &k, host)?;
                                obj.set(k, pv);
                            }
                        }
                    }
                }
                Ok(JsValue::object(obj))
            }
            Expr::Function { name, params, body } => Ok(JsValue::Function(Rc::new(JsFunction {
                name: name.clone(),
                params: params.clone(),
                body: body.clone(),
                is_arrow: false,
                arrow_expr: None,
                env: Rc::clone(env),
                captured_this: None,
            }))),
            Expr::Arrow { params, body } => {
                let (stmts, arrow_expr) = match body {
                    ArrowBody::Block(s) => (s.clone(), None),
                    ArrowBody::Expr(e) => (Vec::new(), Some((**e).clone())),
                };
                Ok(JsValue::Function(Rc::new(JsFunction {
                    name: None,
                    params: params.clone(),
                    body: stmts,
                    is_arrow: true,
                    arrow_expr,
                    env: Rc::clone(env),
                    captured_this: Some(this_val.clone()),
                })))
            }
            Expr::Unary { op, expr } => self.eval_unary(*op, expr, env, this_val, host),
            Expr::Update { op, prefix, target } => self.eval_update(*op, *prefix, target, env, this_val, host),
            Expr::Binary { op, left, right } => {
                let lv = self.eval_expr(left, env, this_val, host)?;
                let rv = self.eval_expr(right, env, this_val, host)?;
                self.eval_binary(*op, lv, rv, host)
            }
            Expr::Logical { op, left, right } => {
                let lv = self.eval_expr(left, env, this_val, host)?;
                let lv_c = self.coerce_if_host(lv.clone(), host);
                match op {
                    LogicalOp::And => {
                        if !lv_c.is_truthy() {
                            Ok(lv)
                        } else {
                            self.eval_expr(right, env, this_val, host)
                        }
                    }
                    LogicalOp::Or => {
                        if lv_c.is_truthy() {
                            Ok(lv)
                        } else {
                            self.eval_expr(right, env, this_val, host)
                        }
                    }
                    LogicalOp::Nullish => {
                        if matches!(lv_c, JsValue::Null | JsValue::Undefined) {
                            self.eval_expr(right, env, this_val, host)
                        } else {
                            Ok(lv)
                        }
                    }
                }
            }
            Expr::Conditional { cond, then_expr, else_expr } => {
                let c = self.eval_expr(cond, env, this_val, host)?;
                if self.coerce_if_host(c, host).is_truthy() {
                    self.eval_expr(then_expr, env, this_val, host)
                } else {
                    self.eval_expr(else_expr, env, this_val, host)
                }
            }
            Expr::Assign { op, target, value } => {
                let rv = self.eval_expr(value, env, this_val, host)?;
                self.assign_target(target, *op, rv, env, this_val, host)
            }
            Expr::Sequence(list) => {
                let mut last = JsValue::Undefined;
                for e in list {
                    last = self.eval_expr(e, env, this_val, host)?;
                }
                Ok(last)
            }
            Expr::Member { object, property, optional } => {
                let obj = self.eval_expr(object, env, this_val, host)?;
                if *optional && matches!(obj, JsValue::Null | JsValue::Undefined) {
                    return Ok(JsValue::Undefined);
                }
                let key = self.eval_member_key(property, env, this_val, host)?;
                self.get_property(&obj, &key, host)
            }
            Expr::Call { callee, args, optional } => self.eval_call(callee, args, *optional, env, this_val, host),
            Expr::New { callee, args } => self.eval_new(callee, args, env, this_val, host),
        }
    }

    fn eval_unary(
        &mut self,
        op: UnaryOp,
        expr: &Expr,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        if op == UnaryOp::Typeof {
            // `typeof undeclared` returns "undefined" without throwing!
            if let Expr::Ident(name) = expr
                && Env::get(env, name).is_none()
                && host.get_global(name).is_none()
            {
                return Ok(JsValue::String("undefined".to_string()));
            }
            let v = self.eval_expr(expr, env, this_val, host)?;
            return Ok(JsValue::String(v.type_of().to_string()));
        }
        if op == UnaryOp::Delete {
            if let Expr::Member { object, property, .. } = expr {
                let obj = self.eval_expr(object, env, this_val, host)?;
                let key = self.eval_member_key(property, env, this_val, host)?;
                if let JsValue::Object(o) = obj {
                    o.borrow_mut().remove(&key);
                }
            }
            return Ok(JsValue::Bool(true));
        }

        let v = self.eval_expr(expr, env, this_val, host)?;
        let v = self.coerce_if_host(v, host);
        match op {
            UnaryOp::Neg => {
                if self.config.enable_vector_math
                    && let JsValue::Array(arr) = &v
                    && arr.borrow().iter().all(|e| matches!(e, JsValue::Number(_)))
                {
                    let neg: Vec<JsValue> = arr.borrow().iter().map(|e| JsValue::Number(-e.to_number())).collect();
                    return Ok(JsValue::array(neg));
                }
                Ok(JsValue::Number(-v.to_number()))
            }
            UnaryOp::Pos => Ok(JsValue::Number(v.to_number())),
            UnaryOp::Not => Ok(JsValue::Bool(!v.is_truthy())),
            UnaryOp::BitNot => Ok(JsValue::Number(!(to_i32(v.to_number())) as f64)),
            UnaryOp::Void => Ok(JsValue::Undefined),
            UnaryOp::Typeof | UnaryOp::Delete => unreachable!(),
        }
    }

    fn eval_update(
        &mut self,
        op: UpdateOp,
        prefix: bool,
        target: &Expr,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        let old = self.eval_expr(target, env, this_val, host)?;
        let old_n = self.coerce_if_host(old, host).to_number();
        let new_n = match op {
            UpdateOp::Inc => old_n + 1.0,
            UpdateOp::Dec => old_n - 1.0,
        };
        self.assign_target(target, AssignOp::Assign, JsValue::Number(new_n), env, this_val, host)?;
        Ok(JsValue::Number(if prefix { new_n } else { old_n }))
    }

    fn eval_binary(&mut self, op: BinaryOp, left: JsValue, right: JsValue, host: &mut dyn HostBridge) -> Result<JsValue, EvalError> {
        if op == BinaryOp::In {
            let key = self.coerce_if_host(left, host).to_js_string();
            let exists = match &right {
                JsValue::Object(o) => o.borrow().map.contains_key(&key),
                JsValue::Array(a) => key.parse::<usize>().is_ok_and(|i| i < a.borrow().len()),
                JsValue::Host(h) => h.props.borrow().contains_key(&key) || self.host_keys_contains(h, &key, host),
                _ => false,
            };
            return Ok(JsValue::Bool(exists));
        }
        if op == BinaryOp::Instanceof {
            let is_inst = match (&left, &right) {
                (JsValue::Array(_), JsValue::NativeFn(nf)) if nf.name == "Array" => true,
                (JsValue::Object(_), JsValue::NativeFn(nf)) if nf.name == "Object" => true,
                (JsValue::Host(h), JsValue::NativeFn(nf)) => h.tag.eq_ignore_ascii_case(&nf.name),
                (JsValue::Host(h), JsValue::Host(rh)) => h.tag.eq_ignore_ascii_case(rh.tag),
                _ => false,
            };
            return Ok(JsValue::Bool(is_inst));
        }

        let l = self.coerce_if_host(left, host);
        let r = self.coerce_if_host(right, host);

        // Legacy After Effects Vector Array Maths!
        if self.config.enable_vector_math
            && !matches!(l, JsValue::String(_))
            && !matches!(r, JsValue::String(_))
            && (l.is_numeric_array() || r.is_numeric_array())
            && let Some(res) = eval_vector_math(op, &l, &r)
        {
            return Ok(res);
        }

        match op {
            BinaryOp::Add => {
                if matches!(l, JsValue::String(_)) || matches!(r, JsValue::String(_)) {
                    Ok(JsValue::String(format!("{}{}", l.to_js_string(), r.to_js_string())))
                } else {
                    Ok(JsValue::Number(l.to_number() + r.to_number()))
                }
            }
            BinaryOp::Sub => Ok(JsValue::Number(l.to_number() - r.to_number())),
            BinaryOp::Mul => Ok(JsValue::Number(l.to_number() * r.to_number())),
            BinaryOp::Div => Ok(JsValue::Number(l.to_number() / r.to_number())),
            BinaryOp::Rem => Ok(JsValue::Number(l.to_number() % r.to_number())),
            BinaryOp::Pow => Ok(JsValue::Number(l.to_number().powf(r.to_number()))),
            BinaryOp::Shl => Ok(JsValue::Number((to_i32(l.to_number()) << (to_u32(r.to_number()) & 0x1F)) as f64)),
            BinaryOp::Shr => Ok(JsValue::Number((to_i32(l.to_number()) >> (to_u32(r.to_number()) & 0x1F)) as f64)),
            BinaryOp::UShr => Ok(JsValue::Number((to_u32(l.to_number()) >> (to_u32(r.to_number()) & 0x1F)) as f64)),
            BinaryOp::BitAnd => Ok(JsValue::Number((to_i32(l.to_number()) & to_i32(r.to_number())) as f64)),
            BinaryOp::BitXor => Ok(JsValue::Number((to_i32(l.to_number()) ^ to_i32(r.to_number())) as f64)),
            BinaryOp::BitOr => Ok(JsValue::Number((to_i32(l.to_number()) | to_i32(r.to_number())) as f64)),
            BinaryOp::Lt => Ok(JsValue::Bool(compare_lt(&l, &r))),
            BinaryOp::Le => Ok(JsValue::Bool(compare_le(&l, &r))),
            BinaryOp::Gt => Ok(JsValue::Bool(compare_lt(&r, &l))),
            BinaryOp::Ge => Ok(JsValue::Bool(compare_le(&r, &l))),
            BinaryOp::StrictEq => Ok(JsValue::Bool(strict_eq(&l, &r))),
            BinaryOp::StrictNe => Ok(JsValue::Bool(!strict_eq(&l, &r))),
            BinaryOp::Eq => Ok(JsValue::Bool(loose_eq(&l, &r))),
            BinaryOp::Ne => Ok(JsValue::Bool(!loose_eq(&l, &r))),
            BinaryOp::In | BinaryOp::Instanceof => unreachable!(),
        }
    }

    fn assign_target(
        &mut self,
        target: &Expr,
        op: AssignOp,
        rhs: JsValue,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        match target {
            Expr::Ident(name) => {
                let new_val = if op == AssignOp::Assign {
                    rhs
                } else {
                    let cur = Env::get(env, name).or_else(|| host.get_global(name)).unwrap_or(JsValue::Undefined);
                    self.apply_compound_assign(op, cur, rhs, host)?
                };
                Env::assign(env, name, new_val.clone())?;
                Ok(new_val)
            }
            Expr::Member { object, property, .. } => {
                let obj = self.eval_expr(object, env, this_val, host)?;
                let key = self.eval_member_key(property, env, this_val, host)?;
                let new_val = if op == AssignOp::Assign {
                    rhs
                } else {
                    let cur = self.get_property(&obj, &key, host)?;
                    self.apply_compound_assign(op, cur, rhs, host)?
                };
                self.set_property(&obj, &key, new_val.clone(), host)?;
                Ok(new_val)
            }
            _ => Err(EvalError::Runtime("Invalid assignment target".to_string())),
        }
    }

    fn apply_compound_assign(&mut self, op: AssignOp, cur: JsValue, rhs: JsValue, host: &mut dyn HostBridge) -> Result<JsValue, EvalError> {
        match op {
            AssignOp::Assign => Ok(rhs),
            AssignOp::Add => self.eval_binary(BinaryOp::Add, cur, rhs, host),
            AssignOp::Sub => self.eval_binary(BinaryOp::Sub, cur, rhs, host),
            AssignOp::Mul => self.eval_binary(BinaryOp::Mul, cur, rhs, host),
            AssignOp::Div => self.eval_binary(BinaryOp::Div, cur, rhs, host),
            AssignOp::Rem => self.eval_binary(BinaryOp::Rem, cur, rhs, host),
            AssignOp::Pow => self.eval_binary(BinaryOp::Pow, cur, rhs, host),
            AssignOp::BitAnd => self.eval_binary(BinaryOp::BitAnd, cur, rhs, host),
            AssignOp::BitOr => self.eval_binary(BinaryOp::BitOr, cur, rhs, host),
            AssignOp::BitXor => self.eval_binary(BinaryOp::BitXor, cur, rhs, host),
            AssignOp::Shl => self.eval_binary(BinaryOp::Shl, cur, rhs, host),
            AssignOp::Shr => self.eval_binary(BinaryOp::Shr, cur, rhs, host),
            AssignOp::UShr => self.eval_binary(BinaryOp::UShr, cur, rhs, host),
            AssignOp::And => Ok(if cur.is_truthy() { rhs } else { cur }),
            AssignOp::Or => Ok(if cur.is_truthy() { cur } else { rhs }),
            AssignOp::Nullish => Ok(if matches!(cur, JsValue::Null | JsValue::Undefined) { rhs } else { cur }),
        }
    }

    fn eval_member_key(
        &mut self,
        prop: &MemberProp,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<String, EvalError> {
        match prop {
            MemberProp::Ident(name) => Ok(name.clone()),
            MemberProp::Computed(expr) => {
                let v = self.eval_expr(expr, env, this_val, host)?;
                Ok(self.coerce_if_host(v, host).to_js_string())
            }
        }
    }

    fn eval_call_args(
        &mut self,
        args: &[CallArg],
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<Vec<JsValue>, EvalError> {
        let mut out = Vec::with_capacity(args.len());
        for a in args {
            let v = self.eval_expr(&a.expr, env, this_val, host)?;
            if a.spread {
                let v = self.coerce_if_host(v, host);
                if let JsValue::Array(arr) = v {
                    out.extend(arr.borrow().iter().cloned());
                } else {
                    out.push(v);
                }
            } else {
                out.push(v);
            }
        }
        Ok(out)
    }

    fn eval_call(
        &mut self,
        callee: &Expr,
        args: &[CallArg],
        optional: bool,
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        // Method call syntax `obj.method(args)` or `obj[key](args)`
        if let Expr::Member { object, property, optional: mem_opt } = callee {
            let obj = self.eval_expr(object, env, this_val, host)?;
            if (*mem_opt || optional) && matches!(obj, JsValue::Null | JsValue::Undefined) {
                return Ok(JsValue::Undefined);
            }
            let method = self.eval_member_key(property, env, this_val, host)?;
            let eval_args = self.eval_call_args(args, env, this_val, host)?;

            // Host object method dispatch first
            if let JsValue::Host(h) = &obj {
                if let Some(res) = host.call_host_method(self, h, &method, &eval_args)? {
                    return Ok(res);
                }
                // Check custom property bag (e.g., user-assigned callbacks) or native prop returning callable
                if let Some(prop_val) = h.get_prop(&method) {
                    if optional && matches!(prop_val, JsValue::Null | JsValue::Undefined) {
                        return Ok(JsValue::Undefined);
                    }
                    return self.invoke_value(&prop_val, &obj, &eval_args, host);
                }
                if let Some(prop_val) = host.get_host_prop(self, h, &method)? {
                    if optional && matches!(prop_val, JsValue::Null | JsValue::Undefined) {
                        return Ok(JsValue::Undefined);
                    }
                    return self.invoke_value(&prop_val, &obj, &eval_args, host);
                }
                // If host object coerces to an array/string/number (e.g., AE Property `.toFixed()` or `.split()`), allow built-in methods on coerced value!
                if let Some(coerced) = host.coerce_host_value(h)
                    && let Some(res) = self.call_builtin_method(&coerced, &method, &eval_args, host)?
                {
                    return Ok(res);
                }
                return Err(EvalError::Runtime(format!("Method '{method}' not found on '{}'", h.tag)));
            }

            // Built-in prototype methods on Array / String / Number / Object / NativeFn static constructors
            if let Some(res) = self.call_builtin_method(&obj, &method, &eval_args, host)? {
                return Ok(res);
            }

            // Standard property lookup on object
            let func_val = self.get_property(&obj, &method, host)?;
            if optional && matches!(func_val, JsValue::Null | JsValue::Undefined) {
                return Ok(JsValue::Undefined);
            }
            return self.invoke_value(&func_val, &obj, &eval_args, host);
        }

        let func_val = self.eval_expr(callee, env, this_val, host)?;
        if optional && matches!(func_val, JsValue::Null | JsValue::Undefined) {
            return Ok(JsValue::Undefined);
        }
        let eval_args = self.eval_call_args(args, env, this_val, host)?;
        self.invoke_value(&func_val, &JsValue::Undefined, &eval_args, host)
    }

    fn eval_new(
        &mut self,
        callee: &Expr,
        args: &[CallArg],
        env: &Rc<RefCell<Env>>,
        this_val: &JsValue,
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        let ctor = self.eval_expr(callee, env, this_val, host)?;
        let eval_args = self.eval_call_args(args, env, this_val, host)?;
        match ctor {
            JsValue::Host(h) => host.call_host_obj(self, &h, &eval_args, true),
            JsValue::NativeFn(nf) => {
                if nf.is_host {
                    host.call_native(self, nf.id, &JsValue::Undefined, &eval_args)
                } else {
                    self.call_std_fn(nf.id, &eval_args, host)
                }
            }
            JsValue::Function(func) => {
                let instance = JsValue::empty_object();
                let res = self.call_js_function(&func, &instance, &eval_args, host)?;
                if matches!(res, JsValue::Object(_) | JsValue::Array(_) | JsValue::Host(_)) {
                    Ok(res)
                } else {
                    Ok(instance)
                }
            }
            other => Err(EvalError::Runtime(format!("Cannot construct non-constructor '{}'", other.type_of()))),
        }
    }

    fn call_js_function(
        &mut self,
        func: &JsFunction,
        this_val: &JsValue,
        args: &[JsValue],
        host: &mut dyn HostBridge,
    ) -> Result<JsValue, EvalError> {
        let fn_env = Env::child(Rc::clone(&func.env), true);
        let eff_this = if func.is_arrow { func.captured_this.clone().unwrap_or(JsValue::Undefined) } else { this_val.clone() };

        // Bind `arguments` array for non-arrow functions
        if !func.is_arrow {
            fn_env.borrow_mut().define("arguments", JsValue::array(args.to_vec()), false);
        }

        for (i, param) in func.params.iter().enumerate() {
            if param.rest {
                let rest = if i < args.len() { args[i..].to_vec() } else { Vec::new() };
                self.bind_pattern(&param.pattern, JsValue::array(rest), VarKind::Let, &fn_env, host)?;
                break;
            }
            let val = match args.get(i) {
                Some(v) if !matches!(v, JsValue::Undefined) => v.clone(),
                _ => {
                    if let Some(def) = &param.default {
                        self.eval_expr(def, &fn_env, &eff_this, host)?
                    } else {
                        JsValue::Undefined
                    }
                }
            };
            self.bind_pattern(&param.pattern, val, VarKind::Let, &fn_env, host)?;
        }

        if let Some(ref expr) = func.arrow_expr {
            return self.eval_expr(expr, &fn_env, &eff_this, host);
        }

        match self.exec_block_stmts(&func.body, &fn_env, &eff_this, host)? {
            ControlFlow::Return(v) => Ok(v),
            ControlFlow::Normal(_) => Ok(JsValue::Undefined),
            ControlFlow::Throw(v) => Err(EvalError::Thrown(v.to_js_string())),
            ControlFlow::Break | ControlFlow::Continue => Err(EvalError::Runtime("Illegal break/continue in function".to_string())),
        }
    }

    pub fn get_property(&mut self, obj: &JsValue, key: &str, host: &mut dyn HostBridge) -> Result<JsValue, EvalError> {
        match obj {
            JsValue::Array(arr) => {
                if key == "length" {
                    return Ok(JsValue::Number(arr.borrow().len() as f64));
                }
                if let Ok(idx) = key.parse::<usize>() {
                    return Ok(arr.borrow().get(idx).cloned().unwrap_or(JsValue::Undefined));
                }
                Ok(JsValue::Undefined)
            }
            JsValue::String(s) => {
                if key == "length" {
                    return Ok(JsValue::Number(s.encode_utf16().count() as f64));
                }
                if let Ok(idx) = key.parse::<usize>() {
                    return Ok(s.chars().nth(idx).map(|c| JsValue::String(c.to_string())).unwrap_or(JsValue::Undefined));
                }
                Ok(JsValue::Undefined)
            }
            JsValue::Object(o) => Ok(o.borrow().get(key).cloned().unwrap_or(JsValue::Undefined)),
            JsValue::Host(h) => {
                if let Some(v) = host.get_host_prop(self, h, key)? {
                    return Ok(v);
                }
                if let Some(v) = h.get_prop(key) {
                    return Ok(v);
                }
                // If host object coerces (e.g., AE Property `[x, y]` indexed with `[0]` or `.length`), index coerced value!
                if let Some(coerced) = host.coerce_host_value(h)
                    && !matches!(coerced, JsValue::Host(_))
                {
                    return self.get_property(&coerced, key, host);
                }
                Ok(JsValue::Undefined)
            }
            JsValue::NativeFn(nf) => match (nf.id, key) {
                (STD_ARRAY, "isArray") => Ok(JsValue::std_fn(STD_ARRAY_IS_ARRAY, "isArray")),
                (STD_ARRAY, "from") => Ok(JsValue::std_fn(STD_ARRAY_FROM, "from")),
                (STD_OBJECT, "keys") => Ok(JsValue::std_fn(STD_OBJECT_KEYS, "keys")),
                (STD_OBJECT, "values") => Ok(JsValue::std_fn(STD_OBJECT_VALUES, "values")),
                (STD_OBJECT, "entries") => Ok(JsValue::std_fn(STD_OBJECT_ENTRIES, "entries")),
                (STD_OBJECT, "assign") => Ok(JsValue::std_fn(STD_OBJECT_ASSIGN, "assign")),
                (STD_OBJECT, "freeze") => Ok(JsValue::std_fn(STD_OBJECT_FREEZE, "freeze")),
                (STD_STRING, "fromCharCode") => Ok(JsValue::std_fn(STD_STRING_FROM_CHAR_CODE, "fromCharCode")),
                (STD_NUMBER, "isNaN") => Ok(JsValue::std_fn(STD_NUMBER_IS_NAN, "isNaN")),
                (STD_NUMBER, "isFinite") => Ok(JsValue::std_fn(STD_NUMBER_IS_FINITE, "isFinite")),
                (STD_NUMBER, "isInteger") => Ok(JsValue::std_fn(STD_NUMBER_IS_INTEGER, "isInteger")),
                (STD_NUMBER, "MAX_VALUE") => Ok(JsValue::Number(f64::MAX)),
                (STD_NUMBER, "MIN_VALUE") => Ok(JsValue::Number(f64::MIN_POSITIVE)),
                (STD_NUMBER, "POSITIVE_INFINITY") => Ok(JsValue::Number(f64::INFINITY)),
                (STD_NUMBER, "NEGATIVE_INFINITY") => Ok(JsValue::Number(f64::NEG_INFINITY)),
                (STD_NUMBER, "NaN") => Ok(JsValue::Number(f64::NAN)),
                _ => Ok(JsValue::Undefined),
            },
            JsValue::Null | JsValue::Undefined => {
                Err(EvalError::Runtime(format!("TypeError: Cannot read property '{key}' of {}", obj.to_js_string())))
            }
            _ => Ok(JsValue::Undefined),
        }
    }

    pub fn set_property(&mut self, obj: &JsValue, key: &str, value: JsValue, host: &mut dyn HostBridge) -> Result<(), EvalError> {
        match obj {
            JsValue::Array(arr) => {
                if key == "length" {
                    let new_len = (value.to_number().max(0.0) as usize).min(self.config.max_array_len);
                    arr.borrow_mut().resize(new_len, JsValue::Undefined);
                    return Ok(());
                }
                if let Ok(idx) = key.parse::<usize>() {
                    if idx >= self.config.max_array_len {
                        return Err(EvalError::Runtime(format!("Array index {idx} exceeds max length")));
                    }
                    let mut b = arr.borrow_mut();
                    if idx >= b.len() {
                        b.resize(idx + 1, JsValue::Undefined);
                    }
                    b[idx] = value;
                }
                Ok(())
            }
            JsValue::Object(o) => {
                o.borrow_mut().set(key.to_string(), value);
                Ok(())
            }
            JsValue::Host(h) => {
                if !host.set_host_prop(self, h, key, value.clone())? {
                    h.set_prop(key.to_string(), value);
                }
                Ok(())
            }
            JsValue::Null | JsValue::Undefined => {
                Err(EvalError::Runtime(format!("TypeError: Cannot set property '{key}' of {}", obj.to_js_string())))
            }
            _ => Ok(()),
        }
    }

    fn coerce_if_host(&self, val: JsValue, host: &mut dyn HostBridge) -> JsValue {
        if let JsValue::Host(ref h) = val
            && let Some(coerced) = host.coerce_host_value(h)
        {
            return coerced;
        }
        val
    }

    fn collect_keys(&self, val: &JsValue, host: &mut dyn HostBridge) -> Vec<String> {
        match val {
            JsValue::Object(o) => o.borrow().keys.clone(),
            JsValue::Array(a) => (0..a.borrow().len()).map(|i| i.to_string()).collect(),
            JsValue::Host(h) => {
                let mut keys = host.host_keys(h);
                for k in h.props.borrow().keys() {
                    if !keys.contains(k) {
                        keys.push(k.clone());
                    }
                }
                keys
            }
            _ => Vec::new(),
        }
    }

    fn host_keys_contains(&self, h: &HostObj, key: &str, host: &mut dyn HostBridge) -> bool {
        host.host_keys(h).iter().any(|k| k == key)
    }

    // -----------------------------------------------------------------------
    // Built-in Standard Library Functions & Prototype Methods
    // -----------------------------------------------------------------------

    fn call_std_fn(&mut self, id: u32, args: &[JsValue], host: &mut dyn HostBridge) -> Result<JsValue, EvalError> {
        let cargs: Vec<JsValue> = args.iter().cloned().map(|v| self.coerce_if_host(v, host)).collect();
        let arg = |i: usize| -> JsValue { cargs.get(i).cloned().unwrap_or(JsValue::Undefined) };
        let num = |i: usize| -> f64 { cargs.get(i).map(JsValue::to_number).unwrap_or(f64::NAN) };

        match id {
            STD_PARSE_INT => {
                let s = arg(0).to_js_string();
                let s = s.trim();
                let radix = if args.len() >= 2 && !matches!(arg(1), JsValue::Undefined) { to_i32(num(1)) } else { 0 };
                let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
                    (true, r)
                } else if let Some(r) = s.strip_prefix('+') {
                    (false, r)
                } else {
                    (false, s)
                };
                let (base, digits_src) = if radix == 0 {
                    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
                        (16_u32, hex)
                    } else {
                        (10_u32, rest)
                    }
                } else if (2..=36).contains(&radix) {
                    let r = if radix == 16 { rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")).unwrap_or(rest) } else { rest };
                    (radix as u32, r)
                } else {
                    return Ok(JsValue::Number(f64::NAN));
                };
                let valid: String = digits_src.chars().take_while(|c| c.is_digit(base)).collect();
                if valid.is_empty() {
                    Ok(JsValue::Number(f64::NAN))
                } else {
                    let val = i64::from_str_radix(&valid, base).map(|v| v as f64).unwrap_or(f64::NAN);
                    Ok(JsValue::Number(if neg { -val } else { val }))
                }
            }
            STD_PARSE_FLOAT => {
                let s = arg(0).to_js_string();
                let t = s.trim_start();
                let mut end = 0;
                let bytes = t.as_bytes();
                if end < bytes.len() && (bytes[end] == b'+' || bytes[end] == b'-') {
                    end += 1;
                }
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if end < bytes.len() && bytes[end] == b'.' {
                    end += 1;
                    while end < bytes.len() && bytes[end].is_ascii_digit() {
                        end += 1;
                    }
                }
                if end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
                    let exp_start = end;
                    end += 1;
                    if end < bytes.len() && (bytes[end] == b'+' || bytes[end] == b'-') {
                        end += 1;
                    }
                    let d_start = end;
                    while end < bytes.len() && bytes[end].is_ascii_digit() {
                        end += 1;
                    }
                    if end == d_start {
                        end = exp_start;
                    }
                }
                let val = t[..end].parse::<f64>().unwrap_or(f64::NAN);
                Ok(JsValue::Number(val))
            }
            STD_IS_NAN => Ok(JsValue::Bool(num(0).is_nan())),
            STD_IS_FINITE => Ok(JsValue::Bool(num(0).is_finite())),
            STD_NUMBER => Ok(JsValue::Number(if args.is_empty() { 0.0 } else { num(0) })),
            STD_STRING => Ok(JsValue::String(if args.is_empty() { String::new() } else { arg(0).to_js_string() })),
            STD_BOOLEAN => Ok(JsValue::Bool(arg(0).is_truthy())),
            STD_ARRAY => {
                if args.len() == 1
                    && let JsValue::Number(n) = arg(0)
                    && n >= 0.0
                    && n.fract() == 0.0
                {
                    let len = (n as usize).min(self.config.max_array_len);
                    return Ok(JsValue::array(vec![JsValue::Undefined; len]));
                }
                Ok(JsValue::array(args.to_vec()))
            }
            STD_OBJECT => {
                if let Some(first) = args.first()
                    && matches!(first, JsValue::Object(_) | JsValue::Array(_) | JsValue::Host(_))
                {
                    return Ok(first.clone());
                }
                Ok(JsValue::empty_object())
            }
            STD_ERROR => {
                let msg = if args.is_empty() { String::new() } else { arg(0).to_js_string() };
                Ok(make_error_object("Error", &msg))
            }
            STD_MATH_ABS => Ok(JsValue::Number(num(0).abs())),
            STD_MATH_ACOS => Ok(JsValue::Number(num(0).acos())),
            STD_MATH_ACOSH => Ok(JsValue::Number(num(0).acosh())),
            STD_MATH_ASIN => Ok(JsValue::Number(num(0).asin())),
            STD_MATH_ASINH => Ok(JsValue::Number(num(0).asinh())),
            STD_MATH_ATAN => Ok(JsValue::Number(num(0).atan())),
            STD_MATH_ATAN2 => Ok(JsValue::Number(num(0).atan2(num(1)))),
            STD_MATH_ATANH => Ok(JsValue::Number(num(0).atanh())),
            STD_MATH_CBRT => Ok(JsValue::Number(num(0).cbrt())),
            STD_MATH_CEIL => Ok(JsValue::Number(num(0).ceil())),
            STD_MATH_COS => Ok(JsValue::Number(num(0).cos())),
            STD_MATH_COSH => Ok(JsValue::Number(num(0).cosh())),
            STD_MATH_EXP => Ok(JsValue::Number(num(0).exp())),
            STD_MATH_EXPM1 => Ok(JsValue::Number(num(0).exp_m1())),
            STD_MATH_FLOOR => Ok(JsValue::Number(num(0).floor())),
            STD_MATH_HYPOT => {
                let sum: f64 = args.iter().map(|v| {
                    let n = self.coerce_if_host(v.clone(), host).to_number();
                    n * n
                }).sum();
                Ok(JsValue::Number(sum.sqrt()))
            }
            STD_MATH_LOG => Ok(JsValue::Number(num(0).ln())),
            STD_MATH_LOG10 => Ok(JsValue::Number(num(0).log10())),
            STD_MATH_LOG1P => Ok(JsValue::Number(num(0).ln_1p())),
            STD_MATH_LOG2 => Ok(JsValue::Number(num(0).log2())),
            STD_MATH_MAX => {
                if args.is_empty() {
                    return Ok(JsValue::Number(f64::NEG_INFINITY));
                }
                let mut acc = f64::NEG_INFINITY;
                for v in args {
                    let n = self.coerce_if_host(v.clone(), host).to_number();
                    if n.is_nan() {
                        return Ok(JsValue::Number(f64::NAN));
                    }
                    if n > acc {
                        acc = n;
                    }
                }
                Ok(JsValue::Number(acc))
            }
            STD_MATH_MIN => {
                if args.is_empty() {
                    return Ok(JsValue::Number(f64::INFINITY));
                }
                let mut acc = f64::INFINITY;
                for v in args {
                    let n = self.coerce_if_host(v.clone(), host).to_number();
                    if n.is_nan() {
                        return Ok(JsValue::Number(f64::NAN));
                    }
                    if n < acc {
                        acc = n;
                    }
                }
                Ok(JsValue::Number(acc))
            }
            STD_MATH_POW => Ok(JsValue::Number(num(0).powf(num(1)))),
            STD_MATH_RANDOM => Ok(JsValue::Number(self.next_rand())),
            STD_MATH_ROUND => {
                let x = num(0);
                // JS Math.round rounds half towards +Infinity: floor(x + 0.5)
                Ok(JsValue::Number(if x.is_nan() || x.is_infinite() { x } else { (x + 0.5).floor() }))
            }
            STD_MATH_SIGN => {
                let x = num(0);
                Ok(JsValue::Number(if x.is_nan() || x == 0.0 { x } else if x > 0.0 { 1.0 } else { -1.0 }))
            }
            STD_MATH_SIN => Ok(JsValue::Number(num(0).sin())),
            STD_MATH_SINH => Ok(JsValue::Number(num(0).sinh())),
            STD_MATH_SQRT => Ok(JsValue::Number(num(0).sqrt())),
            STD_MATH_TAN => Ok(JsValue::Number(num(0).tan())),
            STD_MATH_TANH => Ok(JsValue::Number(num(0).tanh())),
            STD_MATH_TRUNC => Ok(JsValue::Number(num(0).trunc())),
            STD_JSON_PARSE => {
                let s = arg(0).to_js_string();
                let parsed: serde_json::Value =
                    serde_json::from_str(&s).map_err(|e| EvalError::Runtime(format!("SyntaxError: JSON.parse failed: {e}")))?;
                Ok(JsValue::from_json(&parsed))
            }
            STD_JSON_STRINGIFY => {
                let v = arg(0).to_json();
                let indent = args.get(2).map(|x| x.to_number() as usize).unwrap_or(0);
                let out = if indent > 0 {
                    serde_json::to_string_pretty(&v).unwrap_or_default()
                } else {
                    serde_json::to_string(&v).unwrap_or_default()
                };
                Ok(JsValue::String(out))
            }
            STD_ARRAY_IS_ARRAY => Ok(JsValue::Bool(matches!(arg(0), JsValue::Array(_)))),
            STD_ARRAY_FROM => match arg(0) {
                JsValue::Array(a) => Ok(JsValue::array(a.borrow().clone())),
                JsValue::String(s) => Ok(JsValue::array(s.chars().map(|c| JsValue::String(c.to_string())).collect())),
                _ => Ok(JsValue::array(Vec::new())),
            },
            STD_OBJECT_KEYS => {
                let keys = args.first().map(|v| self.collect_keys(v, host)).unwrap_or_default();
                Ok(JsValue::array(keys.into_iter().map(JsValue::String).collect()))
            }
            STD_OBJECT_VALUES => {
                let mut vals = Vec::new();
                if let Some(target) = args.first() {
                    for k in self.collect_keys(target, host) {
                        vals.push(self.get_property(target, &k, host)?);
                    }
                }
                Ok(JsValue::array(vals))
            }
            STD_OBJECT_ENTRIES => {
                let mut pairs = Vec::new();
                if let Some(target) = args.first() {
                    for k in self.collect_keys(target, host) {
                        let v = self.get_property(target, &k, host)?;
                        pairs.push(JsValue::array(vec![JsValue::String(k), v]));
                    }
                }
                Ok(JsValue::array(pairs))
            }
            STD_OBJECT_ASSIGN => {
                let target = args.first().cloned().unwrap_or_else(JsValue::empty_object);
                for src in args.iter().skip(1) {
                    for k in self.collect_keys(src, host) {
                        let v = self.get_property(src, &k, host)?;
                        self.set_property(&target, &k, v, host)?;
                    }
                }
                Ok(target)
            }
            STD_OBJECT_FREEZE => Ok(args.first().cloned().unwrap_or(JsValue::Undefined)),
            STD_STRING_FROM_CHAR_CODE => {
                let mut s = String::new();
                for a in args {
                    let code = (self.coerce_if_host(a.clone(), host).to_number() as u32) & 0xFFFF;
                    if let Some(c) = char::from_u32(code) {
                        s.push(c);
                    }
                }
                Ok(JsValue::String(s))
            }
            STD_NUMBER_IS_NAN => Ok(JsValue::Bool(matches!(arg(0), JsValue::Number(n) if n.is_nan()))),
            STD_NUMBER_IS_FINITE => Ok(JsValue::Bool(matches!(arg(0), JsValue::Number(n) if n.is_finite()))),
            STD_NUMBER_IS_INTEGER => Ok(JsValue::Bool(matches!(arg(0), JsValue::Number(n) if n.is_finite() && n.fract() == 0.0))),
            _ => Err(EvalError::Runtime(format!("Unknown standard library function id {id}"))),
        }
    }

    fn call_builtin_method(
        &mut self,
        obj: &JsValue,
        method: &str,
        args: &[JsValue],
        host: &mut dyn HostBridge,
    ) -> Result<Option<JsValue>, EvalError> {
        match obj {
            JsValue::Array(arr) => self.call_array_method(arr, obj, method, args, host),
            JsValue::String(s) => self.call_string_method(s, method, args, host),
            JsValue::Number(n) => self.call_number_method(*n, method, args, host),
            JsValue::Object(o) => match method {
                "hasOwnProperty" => {
                    let k = args.first().map(|v| self.coerce_if_host(v.clone(), host).to_js_string()).unwrap_or_default();
                    Ok(Some(JsValue::Bool(o.borrow().map.contains_key(&k))))
                }
                "toString" => Ok(Some(JsValue::String(obj.to_js_string()))),
                _ => Ok(None),
            },
            JsValue::Bool(b) if method == "toString" => Ok(Some(JsValue::String(if *b { "true" } else { "false" }.to_string()))),
            _ => Ok(None),
        }
    }

    fn call_array_method(
        &mut self,
        arr: &Rc<RefCell<Vec<JsValue>>>,
        arr_val: &JsValue,
        method: &str,
        args: &[JsValue],
        host: &mut dyn HostBridge,
    ) -> Result<Option<JsValue>, EvalError> {
        let res = match method {
            "push" => {
                let mut b = arr.borrow_mut();
                if b.len() + args.len() > self.config.max_array_len {
                    return Err(EvalError::Runtime("Array push exceeds maximum length".to_string()));
                }
                b.extend(args.iter().cloned());
                JsValue::Number(b.len() as f64)
            }
            "pop" => arr.borrow_mut().pop().unwrap_or(JsValue::Undefined),
            "shift" => {
                let mut b = arr.borrow_mut();
                if b.is_empty() { JsValue::Undefined } else { b.remove(0) }
            }
            "unshift" => {
                let mut b = arr.borrow_mut();
                if b.len() + args.len() > self.config.max_array_len {
                    return Err(EvalError::Runtime("Array unshift exceeds maximum length".to_string()));
                }
                for (i, v) in args.iter().cloned().enumerate() {
                    b.insert(i, v);
                }
                JsValue::Number(b.len() as f64)
            }
            "slice" => {
                let b = arr.borrow();
                let len = b.len() as i64;
                let start = normalize_index(args.first().map(|v| v.to_number() as i64).unwrap_or(0), len);
                let end = normalize_index(args.get(1).and_then(|v| if matches!(v, JsValue::Undefined) { None } else { Some(v.to_number() as i64) }).unwrap_or(len), len);
                let sliced = if start < end { b[start..end].to_vec() } else { Vec::new() };
                JsValue::array(sliced)
            }
            "splice" => {
                let mut b = arr.borrow_mut();
                let len = b.len() as i64;
                let start = normalize_index(args.first().map(|v| v.to_number() as i64).unwrap_or(0), len);
                let del_count = args
                    .get(1)
                    .map(|v| (v.to_number().max(0.0) as usize).min(b.len().saturating_sub(start)))
                    .unwrap_or_else(|| b.len().saturating_sub(start));
                let insert_items = if args.len() > 2 { &args[2..] } else { &[] };
                let removed: Vec<JsValue> = b.splice(start..start + del_count, insert_items.iter().cloned()).collect();
                JsValue::array(removed)
            }
            "concat" => {
                let mut out = arr.borrow().clone();
                for a in args {
                    match a {
                        JsValue::Array(other) => out.extend(other.borrow().iter().cloned()),
                        other => out.push(other.clone()),
                    }
                }
                JsValue::array(out)
            }
            "join" => {
                let sep = args
                    .first()
                    .and_then(|v| if matches!(v, JsValue::Undefined) { None } else { Some(v.to_js_string()) })
                    .unwrap_or_else(|| ",".to_string());
                let joined = arr
                    .borrow()
                    .iter()
                    .map(|v| match v {
                        JsValue::Null | JsValue::Undefined => String::new(),
                        other => other.to_js_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(&sep);
                JsValue::String(joined)
            }
            "reverse" => {
                arr.borrow_mut().reverse();
                arr_val.clone()
            }
            "indexOf" => {
                let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                let from = args.get(1).map(|v| normalize_index(v.to_number() as i64, arr.borrow().len() as i64)).unwrap_or(0);
                let found = arr.borrow().iter().enumerate().skip(from).find(|(_, v)| strict_eq(v, &needle)).map(|(i, _)| i as f64).unwrap_or(-1.0);
                JsValue::Number(found)
            }
            "lastIndexOf" => {
                let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                let found = arr.borrow().iter().enumerate().rev().find(|(_, v)| strict_eq(v, &needle)).map(|(i, _)| i as f64).unwrap_or(-1.0);
                JsValue::Number(found)
            }
            "includes" => {
                let needle = args.first().cloned().unwrap_or(JsValue::Undefined);
                let found = arr.borrow().iter().any(|v| same_value_zero(v, &needle));
                JsValue::Bool(found)
            }
            "at" => {
                let b = arr.borrow();
                let idx = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                let resolved = if idx < 0 { b.len() as i64 + idx } else { idx };
                if resolved >= 0 && (resolved as usize) < b.len() { b[resolved as usize].clone() } else { JsValue::Undefined }
            }
            "fill" => {
                let val = args.first().cloned().unwrap_or(JsValue::Undefined);
                let mut b = arr.borrow_mut();
                let len = b.len() as i64;
                let start = normalize_index(args.get(1).map(|v| v.to_number() as i64).unwrap_or(0), len);
                let end = normalize_index(args.get(2).map(|v| v.to_number() as i64).unwrap_or(len), len);
                for slot in b.iter_mut().take(end).skip(start) {
                    *slot = val.clone();
                }
                arr_val.clone()
            }
            "flat" => {
                let depth = args.first().map(|v| v.to_number().max(0.0) as usize).unwrap_or(1).min(16);
                let items = arr.borrow().clone();
                JsValue::array(flatten_array(&items, depth))
            }
            "map" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.into_iter().enumerate() {
                    let mapped = self.invoke_value(&cb, &JsValue::Undefined, &[item, JsValue::Number(i as f64), arr_val.clone()], host)?;
                    out.push(mapped);
                }
                JsValue::array(out)
            }
            "filter" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let mut out = Vec::new();
                for (i, item) in items.into_iter().enumerate() {
                    let keep = self.invoke_value(&cb, &JsValue::Undefined, &[item.clone(), JsValue::Number(i as f64), arr_val.clone()], host)?;
                    if keep.is_truthy() {
                        out.push(item);
                    }
                }
                JsValue::array(out)
            }
            "forEach" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                for (i, item) in items.into_iter().enumerate() {
                    self.invoke_value(&cb, &JsValue::Undefined, &[item, JsValue::Number(i as f64), arr_val.clone()], host)?;
                }
                JsValue::Undefined
            }
            "reduce" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let (mut acc, start_idx) = if args.len() >= 2 {
                    (args[1].clone(), 0)
                } else if !items.is_empty() {
                    (items[0].clone(), 1)
                } else {
                    return Err(EvalError::Runtime("TypeError: Reduce of empty array with no initial value".to_string()));
                };
                for (i, item) in items.into_iter().enumerate().skip(start_idx) {
                    acc = self.invoke_value(&cb, &JsValue::Undefined, &[acc, item, JsValue::Number(i as f64), arr_val.clone()], host)?;
                }
                acc
            }
            "find" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let mut found = JsValue::Undefined;
                for (i, item) in items.into_iter().enumerate() {
                    if self.invoke_value(&cb, &JsValue::Undefined, &[item.clone(), JsValue::Number(i as f64), arr_val.clone()], host)?.is_truthy() {
                        found = item;
                        break;
                    }
                }
                found
            }
            "findIndex" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let mut found = -1.0;
                for (i, item) in items.into_iter().enumerate() {
                    if self.invoke_value(&cb, &JsValue::Undefined, &[item, JsValue::Number(i as f64), arr_val.clone()], host)?.is_truthy() {
                        found = i as f64;
                        break;
                    }
                }
                JsValue::Number(found)
            }
            "some" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let mut any = false;
                for (i, item) in items.into_iter().enumerate() {
                    if self.invoke_value(&cb, &JsValue::Undefined, &[item, JsValue::Number(i as f64), arr_val.clone()], host)?.is_truthy() {
                        any = true;
                        break;
                    }
                }
                JsValue::Bool(any)
            }
            "every" => {
                let cb = args.first().cloned().unwrap_or(JsValue::Undefined);
                let items = arr.borrow().clone();
                let mut all = true;
                for (i, item) in items.into_iter().enumerate() {
                    if !self.invoke_value(&cb, &JsValue::Undefined, &[item, JsValue::Number(i as f64), arr_val.clone()], host)?.is_truthy() {
                        all = false;
                        break;
                    }
                }
                JsValue::Bool(all)
            }
            "sort" => {
                let mut items = arr.borrow().clone();
                if let Some(cmp) = args.first().filter(|v| !matches!(v, JsValue::Undefined)) {
                    // Insertion/merge sort using JS comparator so we can propagate errors cleanly.
                    for i in 1..items.len() {
                        let mut j = i;
                        while j > 0 {
                            let c = self.invoke_value(cmp, &JsValue::Undefined, &[items[j - 1].clone(), items[j].clone()], host)?;
                            if c.to_number() > 0.0 {
                                items.swap(j - 1, j);
                                j -= 1;
                            } else {
                                break;
                            }
                        }
                    }
                } else {
                    items.sort_by_key(|v| v.to_js_string());
                }
                *arr.borrow_mut() = items;
                arr_val.clone()
            }
            "toString" => JsValue::String(arr_val.to_js_string()),
            _ => return Ok(None),
        };
        Ok(Some(res))
    }

    fn call_string_method(&mut self, s: &str, method: &str, args: &[JsValue], host: &mut dyn HostBridge) -> Result<Option<JsValue>, EvalError> {
        let cargs: Vec<JsValue> = args.iter().cloned().map(|v| self.coerce_if_host(v, host)).collect();
        let arg = |i: usize| -> JsValue { cargs.get(i).cloned().unwrap_or(JsValue::Undefined) };
        let chars: Vec<char> = s.chars().collect();
        let len = chars.len() as i64;

        let res = match method {
            "charAt" => {
                let idx = arg(0).to_number() as i64;
                let out = if idx >= 0 && (idx as usize) < chars.len() { chars[idx as usize].to_string() } else { String::new() };
                JsValue::String(out)
            }
            "charCodeAt" | "codePointAt" => {
                let idx = arg(0).to_number() as i64;
                let out = if idx >= 0 && (idx as usize) < chars.len() { chars[idx as usize] as u32 as f64 } else { f64::NAN };
                JsValue::Number(out)
            }
            "at" => {
                let idx = arg(0).to_number() as i64;
                let resolved = if idx < 0 { len + idx } else { idx };
                if resolved >= 0 && (resolved as usize) < chars.len() {
                    JsValue::String(chars[resolved as usize].to_string())
                } else {
                    JsValue::Undefined
                }
            }
            "slice" => {
                let start = normalize_index(arg(0).to_number() as i64, len);
                let end = normalize_index(if matches!(arg(1), JsValue::Undefined) { len } else { arg(1).to_number() as i64 }, len);
                let out: String = if start < end { chars[start..end].iter().collect() } else { String::new() };
                JsValue::String(out)
            }
            "substring" => {
                let a = (arg(0).to_number().max(0.0) as usize).min(chars.len());
                let b = if matches!(arg(1), JsValue::Undefined) { chars.len() } else { (arg(1).to_number().max(0.0) as usize).min(chars.len()) };
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                JsValue::String(chars[lo..hi].iter().collect())
            }
            "substr" => {
                let start = normalize_index(arg(0).to_number() as i64, len);
                let count = if matches!(arg(1), JsValue::Undefined) {
                    chars.len().saturating_sub(start)
                } else {
                    (arg(1).to_number().max(0.0) as usize).min(chars.len().saturating_sub(start))
                };
                JsValue::String(chars[start..start + count].iter().collect())
            }
            "indexOf" => {
                let needle = arg(0).to_js_string();
                let from = (arg(1).to_number().max(0.0) as usize).min(chars.len());
                let byte_from: usize = chars[..from].iter().map(|c| c.len_utf8()).sum();
                let found = s[byte_from..].find(&needle).map(|b| s[..byte_from + b].chars().count() as f64).unwrap_or(-1.0);
                JsValue::Number(found)
            }
            "lastIndexOf" => {
                let needle = arg(0).to_js_string();
                let found = s.rfind(&needle).map(|b| s[..b].chars().count() as f64).unwrap_or(-1.0);
                JsValue::Number(found)
            }
            "includes" => JsValue::Bool(s.contains(&arg(0).to_js_string())),
            "startsWith" => JsValue::Bool(s.starts_with(&arg(0).to_js_string())),
            "endsWith" => JsValue::Bool(s.ends_with(&arg(0).to_js_string())),
            "toLowerCase" => JsValue::String(s.to_lowercase()),
            "toUpperCase" => JsValue::String(s.to_uppercase()),
            "trim" => JsValue::String(s.trim().to_string()),
            "trimStart" | "trimLeft" => JsValue::String(s.trim_start().to_string()),
            "trimEnd" | "trimRight" => JsValue::String(s.trim_end().to_string()),
            "split" => {
                if args.is_empty() || matches!(arg(0), JsValue::Undefined) {
                    JsValue::array(vec![JsValue::String(s.to_string())])
                } else {
                    let sep = arg(0).to_js_string();
                    let parts: Vec<JsValue> = if sep.is_empty() {
                        s.chars().map(|c| JsValue::String(c.to_string())).collect()
                    } else {
                        s.split(&sep).map(|p| JsValue::String(p.to_string())).collect()
                    };
                    JsValue::array(parts)
                }
            }
            "replace" => {
                let first = arg(0);
                let to = arg(1).to_js_string();
                if let JsValue::Object(ref o) = first
                    && let Some(JsValue::String(pat)) = o.borrow().get("__regex__").cloned()
                {
                    let flags = o
                        .borrow()
                        .get("__flags__")
                        .map(JsValue::to_js_string)
                        .unwrap_or_default();
                    JsValue::String(apply_js_regex_replace(s, &pat, &flags, &to))
                } else {
                    let from = first.to_js_string();
                    JsValue::String(s.replacen(&from, &to, 1))
                }
            }
            "replaceAll" => {
                let from = arg(0).to_js_string();
                let to = arg(1).to_js_string();
                JsValue::String(s.replace(&from, &to))
            }
            "repeat" => {
                let count = (arg(0).to_number().max(0.0) as usize).min(4096);
                JsValue::String(s.repeat(count))
            }
            "padStart" => {
                let target = (arg(0).to_number().max(0.0) as usize).min(4096);
                let pad = if matches!(arg(1), JsValue::Undefined) { " ".to_string() } else { arg(1).to_js_string() };
                if chars.len() >= target || pad.is_empty() {
                    JsValue::String(s.to_string())
                } else {
                    let needed = target - chars.len();
                    let prefix: String = pad.chars().cycle().take(needed).collect();
                    JsValue::String(format!("{prefix}{s}"))
                }
            }
            "padEnd" => {
                let target = (arg(0).to_number().max(0.0) as usize).min(4096);
                let pad = if matches!(arg(1), JsValue::Undefined) { " ".to_string() } else { arg(1).to_js_string() };
                if chars.len() >= target || pad.is_empty() {
                    JsValue::String(s.to_string())
                } else {
                    let needed = target - chars.len();
                    let suffix: String = pad.chars().cycle().take(needed).collect();
                    JsValue::String(format!("{s}{suffix}"))
                }
            }
            "concat" => {
                let mut out = s.to_string();
                for a in args {
                    out.push_str(&self.coerce_if_host(a.clone(), host).to_js_string());
                }
                JsValue::String(out)
            }
            "toString" | "valueOf" => JsValue::String(s.to_string()),
            _ => return Ok(None),
        };
        Ok(Some(res))
    }

    fn call_number_method(&mut self, n: f64, method: &str, args: &[JsValue], host: &mut dyn HostBridge) -> Result<Option<JsValue>, EvalError> {
        let arg0 = args.first().cloned().map(|v| self.coerce_if_host(v, host)).unwrap_or(JsValue::Undefined);
        let res = match method {
            "toFixed" => {
                let digits = (arg0.to_number().clamp(0.0, 20.0)) as usize;
                JsValue::String(format!("{n:.digits$}"))
            }
            "toPrecision" => {
                if matches!(arg0, JsValue::Undefined) {
                    JsValue::String(format_js_number(n))
                } else {
                    let prec = (arg0.to_number().clamp(1.0, 21.0)) as usize;
                    JsValue::String(format!("{n:.prec$}"))
                }
            }
            "toExponential" => {
                if matches!(arg0, JsValue::Undefined) {
                    JsValue::String(format!("{n:e}"))
                } else {
                    let digits = (arg0.to_number().clamp(0.0, 20.0)) as usize;
                    JsValue::String(format!("{n:.digits$e}"))
                }
            }
            "toString" => {
                if matches!(arg0, JsValue::Undefined) {
                    JsValue::String(format_js_number(n))
                } else {
                    let radix = arg0.to_number() as u32;
                    if radix == 16 {
                        JsValue::String(format!("{:x}", n as i64))
                    } else if radix == 2 {
                        JsValue::String(format!("{:b}", n as i64))
                    } else if radix == 8 {
                        JsValue::String(format!("{:o}", n as i64))
                    } else {
                        JsValue::String(format_js_number(n))
                    }
                }
            }
            "valueOf" => JsValue::Number(n),
            _ => return Ok(None),
        };
        Ok(Some(res))
    }
}

/// Legacy After Effects vector array arithmetic:
/// - `[a, b] + [c, d] == [a + c, b + d]` (zero-padded to longer array)
/// - `[a, b] - [c, d] == [a - c, b - d]`
/// - `[a, b] * k == [a * k, b * k]` and `k * [a, b] == [k * a, k * b]`
/// - `[a, b] / k == [a / k, b / k]`
/// - `[a, b] * [c, d] == [a * c, b * d]`
fn eval_vector_math(op: BinaryOp, l: &JsValue, r: &JsValue) -> Option<JsValue> {
    if !matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem) {
        return None;
    }
    match (l, r) {
        (JsValue::Array(la), JsValue::Array(ra)) => {
            let lv = l.as_num_vec()?;
            let rv = r.as_num_vec()?;
            let _ = (la, ra);
            let n = lv.len().max(rv.len());
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let a = lv.get(i).copied().unwrap_or(0.0);
                let b = rv.get(i).copied().unwrap_or(0.0);
                let v = match op {
                    BinaryOp::Add => a + b,
                    BinaryOp::Sub => a - b,
                    BinaryOp::Mul => a * b,
                    BinaryOp::Div => a / b,
                    BinaryOp::Rem => a % b,
                    _ => unreachable!(),
                };
                out.push(JsValue::Number(v));
            }
            Some(JsValue::array(out))
        }
        (JsValue::Array(_), JsValue::Number(k)) => {
            let lv = l.as_num_vec()?;
            let out: Vec<JsValue> = lv
                .into_iter()
                .map(|a| {
                    let v = match op {
                        BinaryOp::Add => a + k,
                        BinaryOp::Sub => a - k,
                        BinaryOp::Mul => a * k,
                        BinaryOp::Div => a / k,
                        BinaryOp::Rem => a % k,
                        _ => unreachable!(),
                    };
                    JsValue::Number(v)
                })
                .collect();
            Some(JsValue::array(out))
        }
        (JsValue::Number(k), JsValue::Array(_)) => {
            let rv = r.as_num_vec()?;
            let out: Vec<JsValue> = rv
                .into_iter()
                .map(|b| {
                    let v = match op {
                        BinaryOp::Add => k + b,
                        BinaryOp::Sub => k - b,
                        BinaryOp::Mul => k * b,
                        BinaryOp::Div => k / b,
                        BinaryOp::Rem => k % b,
                        _ => unreachable!(),
                    };
                    JsValue::Number(v)
                })
                .collect();
            Some(JsValue::array(out))
        }
        _ => None,
    }
}

fn apply_js_regex_replace(input: &str, pattern: &str, flags: &str, replacement: &str) -> String {
    // Common After Effects counter thousands-separator pattern: /\B(?=(\d{3})+(?!\d))/g
    if pattern == r"\B(?=(\d{3})+(?!\d))" || pattern == r"\B(?=(\d{3})+(?!\d))+" {
        let mut out = String::with_capacity(input.len() + input.len() / 3);
        let bytes = input.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i].is_ascii_digit() {
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let digits = &input[start..i];
                let len = digits.len();
                for (idx, ch) in digits.chars().enumerate() {
                    if idx > 0 && (len - idx).is_multiple_of(3) {
                        out.push_str(replacement);
                    }
                    out.push(ch);
                }
            } else {
                let ch = input[i..].chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        return out;
    }
    let global = flags.contains('g');
    let ignore_case = flags.contains('i');
    if !pattern.is_empty() && !pattern.contains(['\\', '(', ')', '[', ']', '^', '$', '*', '+', '?', '{', '}', '|', '.']) {
        if ignore_case {
            let low_in = input.to_ascii_lowercase();
            let low_pat = pattern.to_ascii_lowercase();
            if global {
                let mut out = String::new();
                let mut pos = 0;
                while let Some(rel) = low_in[pos..].find(&low_pat) {
                    out.push_str(&input[pos..pos + rel]);
                    out.push_str(replacement);
                    pos += rel + low_pat.len();
                }
                out.push_str(&input[pos..]);
                return out;
            } else if let Some(rel) = low_in.find(&low_pat) {
                let mut out = String::with_capacity(input.len());
                out.push_str(&input[..rel]);
                out.push_str(replacement);
                out.push_str(&input[rel + low_pat.len()..]);
                return out;
            }
            return input.to_string();
        }
        return if global { input.replace(pattern, replacement) } else { input.replacen(pattern, replacement, 1) };
    }
    input.to_string()
}

fn make_error_object(name: &str, message: &str) -> JsValue {
    let mut obj = JsObject::new();
    obj.set("name", JsValue::String(name.to_string()));
    obj.set("message", JsValue::String(message.to_string()));
    JsValue::object(obj)
}

fn normalize_index(idx: i64, len: i64) -> usize {
    if idx < 0 { (len + idx).max(0) as usize } else { idx.min(len) as usize }
}

fn flatten_array(items: &[JsValue], depth: usize) -> Vec<JsValue> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if depth > 0
            && let JsValue::Array(sub) = item
        {
            out.extend(flatten_array(&sub.borrow(), depth - 1));
        } else {
            out.push(item.clone());
        }
    }
    out
}

fn to_i32(n: f64) -> i32 {
    if !n.is_finite() || n == 0.0 { 0 } else { (n.trunc() as i64) as i32 }
}

fn to_u32(n: f64) -> u32 {
    if !n.is_finite() || n == 0.0 { 0 } else { (n.trunc() as i64) as u32 }
}

fn strict_eq(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Undefined, JsValue::Undefined) | (JsValue::Null, JsValue::Null) => true,
        (JsValue::Bool(x), JsValue::Bool(y)) => x == y,
        (JsValue::Number(x), JsValue::Number(y)) => x == y,
        (JsValue::String(x), JsValue::String(y)) => x == y,
        (JsValue::Array(x), JsValue::Array(y)) => Rc::ptr_eq(x, y),
        (JsValue::Object(x), JsValue::Object(y)) => Rc::ptr_eq(x, y),
        (JsValue::Function(x), JsValue::Function(y)) => Rc::ptr_eq(x, y),
        (JsValue::NativeFn(x), JsValue::NativeFn(y)) => x == y,
        (JsValue::Host(x), JsValue::Host(y)) => x.tag == y.tag && x.id == y.id && x.sub_id == y.sub_id && x.aux == y.aux,
        _ => false,
    }
}

fn same_value_zero(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Number(x), JsValue::Number(y)) if x.is_nan() && y.is_nan() => true,
        _ => strict_eq(a, b),
    }
}

fn loose_eq(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::Null, JsValue::Undefined) | (JsValue::Undefined, JsValue::Null) => true,
        (JsValue::Number(_), JsValue::String(_)) | (JsValue::String(_), JsValue::Number(_)) => a.to_number() == b.to_number(),
        (JsValue::Bool(_), _) | (_, JsValue::Bool(_)) => a.to_number() == b.to_number(),
        _ => strict_eq(a, b),
    }
}

fn compare_lt(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::String(x), JsValue::String(y)) => x < y,
        _ => a.to_number() < b.to_number(),
    }
}

fn compare_le(a: &JsValue, b: &JsValue) -> bool {
    match (a, b) {
        (JsValue::String(x), JsValue::String(y)) => x <= y,
        _ => a.to_number() <= b.to_number(),
    }
}
