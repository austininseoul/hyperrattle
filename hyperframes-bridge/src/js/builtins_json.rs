//! `JSON.parse` / `JSON.stringify`.
use super::*;
use crate::js::value::num_to_string;

struct Writer {
    replacer: Option<Value>,
    allow: Option<Vec<String>>,
    indent: String,
    stack: Vec<*const RefCell<Object>>,
    out: String,
}

const MAX_OUT: usize = 8_000_000;

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Writer {
    /// Applies `toJSON`, the replacer function and primitive wrappers; `None` means "omit".
    fn resolve(&mut self, it: &mut Interp, holder: &Value, key: &str, mut v: Value) -> R<Option<Value>> {
        if is_object(&v) {
            let to_json = it.get(&v, "toJSON")?;
            if to_json.is_function() {
                v = it.call(&to_json, &v, &[Value::str(key)])?;
            }
        }
        if let Some(f) = &self.replacer {
            v = it.call(f, holder, &[Value::str(key), v])?;
        }
        if let Some(p) = own(&v, "@@prim") {
            v = p;
        }
        let omit = matches!(v, Value::Undefined) || v.is_function() || v.type_of() == "symbol";
        Ok((!omit).then_some(v))
    }

    fn newline(&mut self) {
        if !self.indent.is_empty() {
            self.out.push('\n');
            for _ in 0..self.stack.len() {
                self.out.push_str(&self.indent);
            }
        }
    }

    fn write(&mut self, it: &mut Interp, v: &Value) -> R<()> {
        charge(it, 16)?;
        if self.out.len() > MAX_OUT {
            return range_error("Invalid string length");
        }
        match v {
            Value::Null | Value::Undefined => self.out.push_str("null"),
            Value::Bool(b) => self.out.push_str(if *b { "true" } else { "false" }),
            Value::Num(n) if n.is_finite() => self.out.push_str(&num_to_string(*n)),
            Value::Num(_) => self.out.push_str("null"),
            Value::Str(s) => quote(s, &mut self.out),
            Value::Obj(o) => {
                let ptr = Rc::as_ptr(o);
                if self.stack.contains(&ptr) {
                    return type_error("Converting circular structure to JSON");
                }
                if self.stack.len() >= MAX_DEPTH {
                    return range_error("Maximum call stack size exceeded");
                }
                let len = match &o.borrow().kind {
                    ObjectKind::Array(a) => Some(a.len()),
                    _ => None,
                };
                let keys = match (len, &self.allow) {
                    (Some(n), _) => (0..n).map(|i| i.to_string()).collect(),
                    (None, Some(a)) => a.clone(),
                    (None, None) => it.keys(v),
                };
                self.out.push(if len.is_some() { '[' } else { '{' });
                self.stack.push(ptr);
                let mut count = 0;
                for key in keys {
                    let item = it.get(v, &key)?;
                    let item = self.resolve(it, v, &key, item)?;
                    if item.is_none() && len.is_none() {
                        continue;
                    }
                    if count > 0 {
                        self.out.push(',');
                    }
                    count += 1;
                    self.newline();
                    if len.is_none() {
                        quote(&key, &mut self.out);
                        self.out.push_str(if self.indent.is_empty() { ":" } else { ": " });
                    }
                    self.write(it, &item.unwrap_or(Value::Null))?;
                }
                self.stack.pop();
                if count > 0 {
                    self.newline();
                }
                self.out.push(if len.is_some() { ']' } else { '}' });
            }
        }
        Ok(())
    }
}

pub(super) fn stringify(it: &mut Interp, args: &[Value]) -> R {
    let replacer = arg(args, 1);
    let allow = match replacer.as_array() {
        Some(a) => Some(a.iter().map(|v| it.to_str(v)).collect::<R<Vec<_>>>()?),
        None => None,
    };
    let indent = match arg(args, 2) {
        Value::Num(n) => " ".repeat(n.clamp(0.0, 10.0) as usize),
        Value::Str(s) => s.chars().take(10).collect(),
        _ => String::new(),
    };
    let replacer = replacer.is_function().then_some(replacer);
    let mut w = Writer { replacer, allow, indent, stack: Vec::new(), out: String::new() };
    let root = it.new_object();
    put(&root, "", arg(args, 0));
    match w.resolve(it, &root, "", arg(args, 0))? {
        Some(v) => {
            w.write(it, &v)?;
            Ok(string(w.out))
        }
        None => Ok(Value::Undefined),
    }
}

struct Reader<'a> {
    src: &'a str,
    at: usize,
}

fn bad<T>() -> R<T> {
    Err(JsError::new("SyntaxError: Unexpected token in JSON"))
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<u8> {
        let b = self.src.as_bytes();
        while b.get(self.at).is_some_and(|c| matches!(c, b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
        b.get(self.at).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        self.at += usize::from(hit);
        hit
    }

    fn hex(&mut self) -> R<u32> {
        let h = self.src.get(self.at..self.at + 4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(n) = h.and_then(|h| u32::from_str_radix(h, 16).ok()) else { return bad() };
        self.at += 4;
        Ok(n)
    }

    fn text(&mut self) -> R<String> {
        if !self.eat(b'"') {
            return bad();
        }
        let mut out = String::new();
        loop {
            let Some(c) = self.src.get(self.at..).and_then(|s| s.chars().next()) else { return bad() };
            self.at += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let Some(&e) = self.src.as_bytes().get(self.at) else { return bad() };
                    self.at += 1;
                    out.push(match e {
                        b'"' | b'\\' | b'/' => char::from(e),
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let mut n = self.hex()?;
                            if (0xd800..0xdc00).contains(&n) && self.src.get(self.at..self.at + 2) == Some("\\u") {
                                self.at += 2;
                                let low = self.hex()?;
                                n = 0x10000 + ((n - 0xd800) << 10) + (low.wrapping_sub(0xdc00) & 0x3ff);
                            }
                            char::from_u32(n).unwrap_or('\u{fffd}')
                        }
                        _ => return bad(),
                    });
                }
                c if c < ' ' => return bad(),
                c => out.push(c),
            }
        }
    }

    fn value(&mut self, it: &mut Interp, depth: usize) -> R {
        charge(it, 16)?;
        if depth > MAX_DEPTH {
            return range_error("Maximum call stack size exceeded");
        }
        match self.peek() {
            Some(b'"') => self.text().map(string),
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                while !self.eat(b']') {
                    if !items.is_empty() && !self.eat(b',') {
                        return bad();
                    }
                    items.push(self.value(it, depth + 1)?);
                }
                Ok(it.new_array(items))
            }
            Some(b'{') => {
                self.at += 1;
                let out = it.new_object();
                let mut first = true;
                while !self.eat(b'}') {
                    if !first && !self.eat(b',') {
                        return bad();
                    }
                    first = false;
                    self.peek();
                    let k = self.text()?;
                    if !self.eat(b':') {
                        return bad();
                    }
                    let v = self.value(it, depth + 1)?;
                    put(&out, &k, v);
                }
                Ok(out)
            }
            _ => {
                let rest = self.src.get(self.at..).unwrap_or_default();
                for (word, v) in [("true", Value::Bool(true)), ("false", Value::Bool(false)), ("null", Value::Null)] {
                    if rest.starts_with(word) {
                        self.at += word.len();
                        return Ok(v);
                    }
                }
                let end = rest.find(|c: char| !c.is_ascii_digit() && !"+-.eE".contains(c)).unwrap_or(rest.len());
                let token = rest.get(..end).filter(|t| !t.starts_with(['+', '.']));
                let Some(n) = token.and_then(|t| t.parse::<f64>().ok()) else { return bad() };
                self.at += end;
                Ok(Value::Num(n))
            }
        }
    }
}

fn revive(it: &mut Interp, f: &Value, holder: &Value, key: &str, depth: usize) -> R {
    let v = it.get(holder, key)?;
    if is_object(&v) && depth <= MAX_DEPTH {
        for k in it.keys(&v) {
            let new = revive(it, f, &v, &k, depth + 1)?;
            match &v {
                Value::Obj(o) if matches!(new, Value::Undefined) && v.as_array().is_none() => {
                    o.borrow_mut().remove(&k);
                }
                _ => it.set(&v, &k, new)?,
            }
        }
    }
    it.call(f, holder, &[Value::str(key), v])
}

pub(super) fn install(it: &mut Interp) {
    let json = it.new_object();
    let table: &[(&str, Method)] = &[
        ("stringify", |it, _, a| stringify(it, a)),
        ("parse", |it, _, a| {
            let src = it.to_str(&arg(a, 0))?;
            let mut r = Reader { src: &src, at: 0 };
            let v = r.value(it, 0)?;
            if r.peek().is_some() {
                return bad();
            }
            let f = arg(a, 1);
            if !f.is_function() {
                return Ok(v);
            }
            let root = it.new_object();
            put(&root, "", v);
            revive(it, &f, &root, "", 0)
        }),
    ];
    methods(it, &json, table);
    hide(&json);
    it.set_global("JSON", json);
}
