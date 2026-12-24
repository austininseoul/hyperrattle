//! `document` / `window` / element host objects.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use super::ScriptEnv;
use crate::anim::canonical_property;
use crate::api::{HfDiagnostic, HfRect};
use crate::css::color::{format_color, parse_color};
use crate::css::values::{UnitCtx, parse_len, parse_transform, split_top_level};
use crate::dom::{Dom, NodeId, NodeKind};
use crate::js::{HostHooks, Interp, JsError, Value};
use crate::media::svg::{path_length, path_to_beziers};

type R = Result<Value, JsError>;

/// Upper bound on `requestAnimationFrame` callbacks per realm, so self-rescheduling loops terminate.
const MAX_FRAMES: u32 = 4;
/// Upper bound on the DOM arena, so scripted creation loops cannot exhaust memory.
const MAX_NODES: usize = 100_000;

/// One script-made visual change, already canonicalised (`anim.rs` property names and value types):
/// style and transform writes, `textContent` (`"text"`), numeric/string attributes (`"attr:NAME"`).
#[derive(Clone, Debug, PartialEq)]
pub struct DomWrite {
    pub node: NodeId,
    pub property: String,
    pub value: serde_json::Value,
}

/// Shared state behind every host object. Elements are `Interp::host("element", node_id)`.
pub struct DomHost {
    pub dom: RefCell<Dom>,
    pub env: ScriptEnv,
    pub diagnostics: RefCell<Vec<HfDiagnostic>>,
    /// While `Some`, style/text/attribute writes are logged here *instead of* mutating the DOM's authored
    /// state permanently (used when sampling `onUpdate` callbacks and seekable adapters at frame times).
    pub writes: RefCell<Option<Vec<DomWrite>>>,
    /// Bumped on every DOM mutation, for caching.
    pub version: Cell<u64>,
    /// `document.currentScript`, set by the script runner.
    pub current_script: Cell<Option<NodeId>>,
    /// Values written while sampling, visible to later reads; stale once `writes` is taken or emptied.
    overlay: RefCell<HashMap<(NodeId, String), String>>,
    listeners: RefCell<Vec<(String, Value)>>,
    frames: Cell<u32>,
    me: Weak<DomHost>,
}

impl DomHost {
    pub fn new(dom: Dom, env: ScriptEnv) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            dom: RefCell::new(dom),
            env,
            diagnostics: RefCell::new(Vec::new()),
            writes: RefCell::new(None),
            version: Cell::new(0),
            current_script: Cell::new(None),
            overlay: RefCell::default(),
            listeners: RefCell::default(),
            frames: Cell::new(0),
            me: me.clone(),
        })
    }

    fn sampling(&self) -> bool {
        let writes = self.writes.borrow();
        if writes.as_ref().is_none_or(Vec::is_empty) {
            self.overlay.borrow_mut().clear();
        }
        writes.is_some()
    }

    fn overlaid(&self, n: NodeId, key: &str) -> Option<String> {
        if !self.sampling() {
            return None;
        }
        self.overlay.borrow().get(&(n, key.to_string())).cloned()
    }

    fn log(&self, node: NodeId, key: String, raw: &str, writes: Vec<(String, serde_json::Value)>) {
        self.sampling();
        self.overlay.borrow_mut().insert((node, key), raw.to_string());
        if let Some(log) = self.writes.borrow_mut().as_mut() {
            log.extend(writes.into_iter().map(|(property, value)| DomWrite { node, property, value }));
        }
    }

    fn touch(&self) {
        self.version.set(self.version.get().wrapping_add(1));
    }

    fn inline_decls(&self, n: NodeId) -> Vec<(String, String)> {
        let dom = self.dom.borrow();
        split_top_level(dom.attr(n, "style").unwrap_or(""), ';')
            .iter()
            .filter_map(|d| d.split_once(':'))
            .map(|(k, v)| {
                let k = k.trim();
                let k = if k.starts_with("--") { k.to_string() } else { k.to_ascii_lowercase() };
                (k, v.trim().to_string())
            })
            .collect()
    }

    fn style_get(&self, n: NodeId, prop: &str) -> String {
        if let Some(v) = self.overlaid(n, &format!("style:{prop}")) {
            return v;
        }
        self.inline_decls(n).into_iter().rev().find(|d| d.0 == prop).map(|d| d.1).unwrap_or_default()
    }

    /// Sets (or removes, for an empty value) one inline declaration.
    fn style_set(&self, n: NodeId, prop: &str, value: &str) {
        let value = value.trim();
        if self.sampling() {
            let writes = self.canonical_writes(n, prop, value);
            self.log(n, format!("style:{prop}"), value, writes);
            return;
        }
        let mut decls = self.inline_decls(n);
        match decls.iter().position(|d| d.0 == prop) {
            Some(_) if value.is_empty() => decls.retain(|d| d.0 != prop),
            Some(i) => {
                if let Some(d) = decls.get_mut(i) {
                    d.1 = value.to_string();
                }
            }
            None if value.is_empty() => return,
            None => decls.push((prop.to_string(), value.to_string())),
        }
        let text: Vec<String> = decls.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        self.dom.borrow_mut().set_attr(n, "style", &text.join("; "));
        self.touch();
    }

    fn canonical_writes(&self, n: NodeId, prop: &str, value: &str) -> Vec<(String, serde_json::Value)> {
        use serde_json::json;
        if value.is_empty() {
            return Vec::new();
        }
        let font = (self.env.computed)(&self.dom.borrow(), n, "font-size")
            .and_then(|s| s.trim_end_matches("px").parse().ok())
            .unwrap_or(16.0);
        let ctx = UnitCtx { font_size: font, viewport: self.env.viewport, ..UnitCtx::default() };
        if prop == "transform" {
            let t = parse_transform(value, &ctx);
            return [
                ("x", t.x),
                ("y", t.y),
                ("z", t.z),
                ("xPercent", t.x_percent),
                ("yPercent", t.y_percent),
                ("scaleX", t.scale_x),
                ("scaleY", t.scale_y),
                ("rotation", t.rotation),
                ("rotationX", t.rotation_x),
                ("rotationY", t.rotation_y),
                ("skewX", t.skew_x),
                ("skewY", t.skew_y),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        }
        if prop == "display" {
            return vec![("visible".into(), json!(if value == "none" { 0 } else { 1 }))];
        }
        let mut out = Vec::new();
        for name in canonical_property(prop) {
            let v = match name.as_str() {
                "visible" if prop == "visibility" => json!(if value == "hidden" { 0 } else { 1 }),
                "visible" => json!(if value.parse::<f64>() == Ok(0.0) { 0 } else { 1 }),
                "color" | "backgroundColor" | "borderColor" | "fill" | "stroke" => {
                    parse_color(value).map_or_else(|| json!(value), |c| json!(format_color(c)))
                }
                "clipPath" | "filter" | "boxShadow" => json!(value),
                _ => match value.parse::<f64>() {
                    Ok(v) if v.is_finite() => json!(v),
                    _ => match parse_len(value, &ctx) {
                        Some(l) if l.pct == 0.0 => json!(l.px),
                        _ => json!(value),
                    },
                },
            };
            out.push((name, v));
        }
        out
    }

    fn attr_get(&self, n: NodeId, name: &str) -> Option<String> {
        self.overlaid(n, &format!("attr:{}", name.to_ascii_lowercase()))
            .or_else(|| self.dom.borrow().attr(n, name).map(str::to_string))
    }

    fn attr_set(&self, n: NodeId, name: &str, value: &str) {
        if self.sampling() {
            if name.eq_ignore_ascii_case("style") {
                for decl in split_top_level(value, ';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        self.style_set(n, k.trim(), v);
                    }
                }
                return;
            }
            let json = match value.trim().parse::<f64>() {
                Ok(v) if v.is_finite() => serde_json::json!(v),
                _ => serde_json::json!(value),
            };
            let key = format!("attr:{}", name.to_ascii_lowercase());
            self.log(n, key, value, vec![(format!("attr:{name}"), json)]);
            return;
        }
        self.dom.borrow_mut().set_attr(n, name, value);
        self.touch();
    }

    fn text_get(&self, n: NodeId) -> String {
        self.overlaid(n, "text").unwrap_or_else(|| self.dom.borrow().text_content(n))
    }

    fn text_set(&self, n: NodeId, text: &str) {
        if self.sampling() {
            self.log(n, "text".into(), text, vec![("text".into(), serde_json::json!(text))]);
            return;
        }
        self.dom.borrow_mut().set_text_content(n, text);
        self.touch();
    }

    /// Whether structural changes under `parent` are allowed (attached nodes are frozen while sampling).
    fn may_mutate(&self, parent: NodeId) -> bool {
        !self.sampling() || !self.dom.borrow().is_attached(parent)
    }

    fn set_inner_html(&self, n: NodeId, html: &str) {
        if self.sampling() && !html.contains('<') {
            self.text_set(n, &crate::dom::tokenizer::decode_entities(html));
            return;
        }
        if !self.may_mutate(n) {
            return;
        }
        let mut dom = self.dom.borrow_mut();
        for c in dom.children(n).to_vec() {
            dom.detach(c);
        }
        if dom.nodes.len() < MAX_NODES {
            dom.append_fragment(n, html);
        }
        drop(dom);
        self.touch();
    }

    /// Inserts nodes (fragments are unpacked) under `parent` before `before`.
    fn insert(&self, parent: NodeId, nodes: &[NodeId], before: Option<NodeId>) {
        if !self.may_mutate(parent) {
            return;
        }
        let mut dom = self.dom.borrow_mut();
        for &node in nodes {
            if dom.tag(node) == "#fragment" {
                for c in dom.children(node).to_vec() {
                    dom.insert_before(parent, c, before);
                }
            } else {
                dom.insert_before(parent, node, before);
            }
        }
        drop(dom);
        self.touch();
    }

    fn remove_node(&self, n: NodeId) {
        let parent = self.dom.borrow().parent(n);
        if parent.is_some_and(|p| self.may_mutate(p)) {
            self.dom.borrow_mut().detach(n);
            self.touch();
        }
    }

    /// Converts method arguments to nodes; non-nodes become text nodes.
    fn arg_nodes(&self, it: &mut Interp, args: &[Value]) -> Result<Vec<NodeId>, JsError> {
        let mut out = Vec::new();
        for a in args {
            if let Some(n) = node_of(a) {
                out.push(n);
            } else {
                let s = it.to_str(a)?;
                let mut dom = self.dom.borrow_mut();
                if dom.nodes.len() < MAX_NODES {
                    out.push(dom.create_text(&s));
                }
            }
        }
        Ok(out)
    }

    fn rect(&self, n: NodeId) -> HfRect {
        (self.env.rect)(&self.dom.borrow(), n).unwrap_or(HfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 })
    }

    fn computed(&self, n: NodeId, prop: &str) -> String {
        if let Some(v) = self.overlaid(n, &format!("style:{prop}")) {
            return v;
        }
        let dom = self.dom.borrow();
        (self.env.computed)(&dom, n, prop).unwrap_or_default()
    }

    /// Bezier path data, or a polyline, for the geometry of an SVG shape.
    fn shape_path(&self, n: NodeId) -> String {
        let dom = self.dom.borrow();
        let num = |a: &str| dom.attr(n, a).and_then(|v| v.trim().trim_end_matches("px").parse().ok()).unwrap_or(0.0);
        match dom.tag(n) {
            "path" => dom.attr(n, "d").unwrap_or("").to_string(),
            "line" => format!("M{} {}L{} {}", num("x1"), num("y1"), num("x2"), num("y2")),
            "rect" => {
                let (x, y, w, h): (f64, f64, f64, f64) = (num("x"), num("y"), num("width"), num("height"));
                format!("M{x} {y}h{w}v{h}h{}Z", -w)
            }
            tag @ ("circle" | "ellipse") => {
                let (cx, cy): (f64, f64) = (num("cx"), num("cy"));
                let (rx, ry): (f64, f64) =
                    if tag == "circle" { (num("r"), num("r")) } else { (num("rx"), num("ry")) };
                let r = cx + rx;
                let l = cx - rx;
                format!("M{r} {cy}A{rx} {ry} 0 1 1 {l} {cy}A{rx} {ry} 0 1 1 {r} {cy}Z")
            }
            tag @ ("polyline" | "polygon") => {
                let p = dom.attr(n, "points").unwrap_or("").trim();
                if p.is_empty() {
                    String::new()
                } else {
                    format!("M{p}{}", if tag == "polygon" { "Z" } else { "" })
                }
            }
            _ => String::new(),
        }
    }
}

/// Product of an SVG `transform` attribute; `None` when it holds no transform.
fn svg_matrix(text: &str) -> Option<[f64; 6]> {
    let mut out: Option<[f64; 6]> = None;
    for call in text.split(')') {
        let Some((name, args)) = call.split_once('(') else { continue };
        let v: Vec<f64> = args.split([' ', ',']).filter_map(|s| s.trim().parse().ok()).collect();
        let at = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
        let m = match name.trim_matches([' ', ',', '\n', '\t']) {
            "matrix" => [at(0, 1.0), at(1, 0.0), at(2, 0.0), at(3, 1.0), at(4, 0.0), at(5, 0.0)],
            "translate" => [1.0, 0.0, 0.0, 1.0, at(0, 0.0), at(1, 0.0)],
            "scale" => [at(0, 1.0), 0.0, 0.0, at(1, at(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let (s, c) = at(0, 0.0).to_radians().sin_cos();
                let (x, y) = (at(1, 0.0), at(2, 0.0));
                [c, s, -s, c, x - c * x + s * y, y - s * x - c * y]
            }
            "skewX" => [1.0, 0.0, at(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, at(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => continue,
        };
        out = Some(out.map_or(m, |p| {
            [
                p[0] * m[0] + p[2] * m[1],
                p[1] * m[0] + p[3] * m[1],
                p[0] * m[2] + p[2] * m[3],
                p[1] * m[2] + p[3] * m[3],
                p[0] * m[4] + p[2] * m[5] + p[4],
                p[1] * m[4] + p[3] * m[5] + p[5],
            ]
        }));
    }
    out
}

fn point_at(d: &str, distance: f64) -> [f64; 2] {
    let mut left = distance.max(0.0);
    let mut last = [0.0; 2];
    for path in path_to_beziers(d).unwrap_or_default() {
        let count = path.vertices.len();
        let segments = if path.closed { count } else { count.saturating_sub(1) };
        if let Some(v) = path.vertices.first() {
            last = v.pos;
        }
        for i in 0..segments {
            let (Some(a), Some(b)) = (path.vertices.get(i), path.vertices.get((i + 1) % count)) else { continue };
            let p = [
                a.pos,
                [a.pos[0] + a.out_tangent[0], a.pos[1] + a.out_tangent[1]],
                [b.pos[0] + b.in_tangent[0], b.pos[1] + b.in_tangent[1]],
                b.pos,
            ];
            for step in 1..=32 {
                let t = f64::from(step) / 32.0;
                let u = 1.0 - t;
                let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                let q: [f64; 2] = std::array::from_fn(|k| p.iter().zip(w).map(|(p, w)| p[k] * w).sum());
                let len = (q[0] - last[0]).hypot(q[1] - last[1]);
                if len >= left && len > 0.0 {
                    let f = left / len;
                    return [last[0] + (q[0] - last[0]) * f, last[1] + (q[1] - last[1]) * f];
                }
                left -= len;
                last = q;
            }
        }
    }
    last
}

fn kebab(name: &str) -> String {
    if name.starts_with("--") {
        return name.to_string();
    }
    if name == "cssFloat" {
        return "float".into();
    }
    let mut out = String::with_capacity(name.len() + 4);
    if name.starts_with("webkit") {
        out.push('-');
    }
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// JS value of a DOM node (identity-preserving).
pub fn element_value(it: &mut Interp, node: NodeId) -> Value {
    it.host("element", node)
}

/// The DOM node behind a value made by [`element_value`].
pub fn node_of(v: &Value) -> Option<NodeId> {
    match v.as_host() {
        Some(("element", id)) => Some(id),
        _ => None,
    }
}

/// Runs the listeners registered on `window` / `document` for `name`.
pub fn fire_event(it: &mut Interp, host: &DomHost, name: &str) {
    let funcs: Vec<Value> = host.listeners.borrow().iter().filter(|l| l.0 == name).map(|l| l.1.clone()).collect();
    if funcs.is_empty() {
        return;
    }
    let event = it.new_object();
    let window = it.window();
    if let Err(e) = it.set(&event, "type", Value::str(name)) {
        host.diagnose("script-event-error", e.to_string());
    }
    for f in funcs {
        if let Err(e) = it.call(&f, &window, std::slice::from_ref(&event)) {
            host.diagnose("script-event-error", format!("{name} listener: {e}"));
        }
    }
}

/// Resolves a GSAP / `querySelectorAll` target: selector string, element, array-like of either, nested arrays.
/// Plain JS objects are not DOM nodes and are skipped. `scope` limits selector strings to a subtree.
pub fn resolve_nodes(it: &mut Interp, host: &DomHost, v: &Value, scope: Option<NodeId>) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![(v.clone(), 0u8)];
    let mut budget = 100_000u32;
    while let Some((v, depth)) = stack.pop() {
        let Some(left) = budget.checked_sub(1) else { break };
        budget = left;
        let found = match &v {
            Value::Str(s) => host.dom.borrow().query_selector_all(scope.unwrap_or(0), s),
            _ if node_of(&v).is_some() => node_of(&v).into_iter().collect(),
            Value::Obj(_) if depth < 8 && !v.is_function() => {
                let list = v.as_array().or_else(|| {
                    let len = it.get(&v, "length").ok()?;
                    matches!(len, Value::Num(n) if (0.0..1e5).contains(&n)).then(|| it.iterate(&v).ok())?
                });
                stack.extend(list.unwrap_or_default().into_iter().rev().map(|v| (v, depth + 1)));
                Vec::new()
            }
            _ => Vec::new(),
        };
        out.extend(found.into_iter().filter(|n| seen.insert(*n)));
    }
    out
}

const ELEMENT_METHODS: &[&str] = &[
    "getAttribute", "setAttribute", "setAttributeNS", "getAttributeNS", "removeAttribute", "hasAttribute",
    "toggleAttribute", "getAttributeNames", "querySelector", "querySelectorAll", "getElementsByClassName",
    "getElementsByTagName", "closest", "matches", "contains", "append", "prepend", "appendChild",
    "insertBefore", "insertAdjacentHTML", "insertAdjacentElement", "replaceChildren", "replaceWith",
    "replaceChild", "removeChild", "remove", "before", "after", "cloneNode", "getBoundingClientRect", "getBBox",
    "getTotalLength", "getPointAtLength", "addEventListener", "removeEventListener", "dispatchEvent",
    "animate", "play", "pause", "load", "focus", "blur", "click", "scrollIntoView", "setProperty",
    "getContext", "getElementById", "normalize", "hasChildNodes", "createSVGPoint",
];

const CANVAS_NOOPS: &[&str] = &[
    "arc", "arcTo", "beginPath", "bezierCurveTo", "clearRect", "clip", "closePath", "drawImage", "ellipse",
    "fill", "fillRect", "fillText", "lineTo", "moveTo", "putImageData", "quadraticCurveTo", "rect",
    "resetTransform", "restore", "rotate", "roundRect", "save", "scale", "setLineDash", "setTransform",
    "stroke", "strokeRect", "strokeText", "transform", "translate",
];

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or_default()
}

fn opt_node(it: &mut Interp, n: Option<NodeId>) -> Value {
    n.map_or(Value::Null, |n| element_value(it, n))
}

fn node_array(it: &mut Interp, nodes: Vec<NodeId>) -> Value {
    let items = nodes.into_iter().map(|n| element_value(it, n)).collect();
    it.new_array(items)
}

fn object(it: &mut Interp, fields: Vec<(&str, Value)>) -> R {
    let o = it.new_object();
    for (k, v) in fields {
        it.set(&o, k, v)?;
    }
    Ok(o)
}

fn rect_value(it: &mut Interp, r: HfRect) -> R {
    let fields = [
        ("x", r.x),
        ("y", r.y),
        ("width", r.width),
        ("height", r.height),
        ("left", r.x),
        ("top", r.y),
        ("right", r.x + r.width),
        ("bottom", r.y + r.height),
    ];
    object(it, fields.into_iter().map(|(k, v)| (k, Value::Num(v))).collect())
}

fn from_json(it: &mut Interp, v: &serde_json::Value) -> R {
    use serde_json::Value as J;
    Ok(match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => Value::Num(n.as_f64().unwrap_or(f64::NAN)),
        J::String(s) => Value::str(s),
        J::Array(a) => {
            let items = a.iter().map(|v| from_json(it, v)).collect::<Result<_, _>>()?;
            it.new_array(items)
        }
        J::Object(m) => {
            let o = it.new_object();
            for (k, v) in m {
                let v = from_json(it, v)?;
                it.set(&o, k, v)?;
            }
            o
        }
    })
}

fn noop(it: &mut Interp, name: &str) -> Value {
    it.native(name, |_, _, _| Ok(Value::Undefined))
}

impl DomHost {
    fn diagnose(&self, code: &str, message: String) {
        let mut list = self.diagnostics.borrow_mut();
        if list.len() < 200 {
            list.push(HfDiagnostic {
                severity: crate::api::DiagnosticSeverity::Warning,
                code: code.to_string(),
                message,
                element_id: None,
                attribute: None,
                span: None,
            });
        }
    }

    /// A native bound weakly to this host.
    fn bound(
        &self,
        it: &mut Interp,
        name: &str,
        f: impl Fn(&DomHost, &mut Interp, &[Value]) -> R + 'static,
    ) -> Value {
        let me = self.me.clone();
        it.native(name, move |it, _, args| match me.upgrade() {
            Some(host) => f(&host, it, args),
            None => Ok(Value::Undefined),
        })
    }

    fn listen(&self, args: &[Value]) {
        let func = arg(args, 1);
        let name = arg(args, 0).to_js_string();
        if func.is_function() && matches!(name.as_str(), "load" | "DOMContentLoaded") {
            let mut list = self.listeners.borrow_mut();
            if list.len() < 1000 {
                list.push((name, func));
            }
        }
    }

    fn element_method(&self, it: &mut Interp, n: NodeId, name: &str, args: &[Value]) -> R {
        let a0 = arg(args, 0);
        let s0 = if node_of(&a0).is_none() && !a0.is_nullish() { it.to_str(&a0)? } else { String::new() };
        Ok(match name {
            "getAttribute" => self.attr_get(n, &s0).map_or(Value::Null, |v| Value::str(&v)),
            "getAttributeNS" => {
                let name = it.to_str(&arg(args, 1))?;
                self.attr_get(n, &name).map_or(Value::Null, |v| Value::str(&v))
            }
            "hasAttribute" => Value::Bool(self.attr_get(n, &s0).is_some()),
            "setAttribute" => {
                let v = it.to_str(&arg(args, 1))?;
                self.attr_set(n, &s0, &v);
                Value::Undefined
            }
            "setAttributeNS" => {
                let name = it.to_str(&arg(args, 1))?;
                let v = it.to_str(&arg(args, 2))?;
                self.attr_set(n, &name, &v);
                Value::Undefined
            }
            "removeAttribute" => {
                if !self.sampling() {
                    self.dom.borrow_mut().remove_attr(n, &s0);
                    self.touch();
                }
                Value::Undefined
            }
            "toggleAttribute" => {
                let has = self.attr_get(n, &s0).is_some();
                let want = args.get(1).map_or(!has, Value::truthy);
                if want && !has {
                    self.attr_set(n, &s0, "");
                } else if !want && has && !self.sampling() {
                    self.dom.borrow_mut().remove_attr(n, &s0);
                    self.touch();
                }
                Value::Bool(want)
            }
            "getAttributeNames" => {
                let names: Vec<Value> = self.dom.borrow().element(n).map_or_else(Vec::new, |e| {
                    e.attrs.iter().map(|a| Value::str(&a.name)).collect()
                });
                it.new_array(names)
            }
            "querySelector" => {
                let found = self.dom.borrow().query_selector(n, &s0);
                opt_node(it, found)
            }
            "querySelectorAll" => {
                let found = self.dom.borrow().query_selector_all(n, &s0);
                node_array(it, found)
            }
            "getElementsByClassName" | "getElementsByTagName" => {
                let found = self.elements_by(n, &s0, name == "getElementsByClassName");
                node_array(it, found)
            }
            "closest" => {
                let found = self.dom.borrow().closest(n, &s0);
                opt_node(it, found)
            }
            "matches" => Value::Bool(self.dom.borrow().matches(n, &s0)),
            "contains" => {
                let mut cur = node_of(&a0);
                let dom = self.dom.borrow();
                while cur.is_some_and(|c| c != n) {
                    cur = cur.and_then(|c| dom.parent(c));
                }
                Value::Bool(cur.is_some())
            }
            "append" | "prepend" | "replaceChildren" => {
                let nodes = self.arg_nodes(it, args)?;
                if name == "replaceChildren" {
                    self.set_inner_html(n, "");
                }
                let first = (name == "prepend").then(|| self.dom.borrow().children(n).first().copied()).flatten();
                self.insert(n, &nodes, first);
                Value::Undefined
            }
            "appendChild" => {
                if let Some(c) = node_of(&a0) {
                    self.insert(n, &[c], None);
                }
                a0
            }
            "insertBefore" => {
                if let Some(c) = node_of(&a0) {
                    self.insert(n, &[c], node_of(&arg(args, 1)));
                }
                a0
            }
            "before" | "after" | "replaceWith" => {
                let nodes = self.arg_nodes(it, args)?;
                let place = {
                    let dom = self.dom.borrow();
                    dom.parent(n).map(|p| {
                        let next = dom.children(p).iter().skip_while(|&&c| c != n).skip(1);
                        let next = next.copied().find(|c| !nodes.contains(c));
                        (p, if name == "before" { Some(n) } else { next })
                    })
                };
                if let Some((parent, before)) = place {
                    if name == "replaceWith" {
                        self.remove_node(n);
                    }
                    self.insert(parent, &nodes, before);
                }
                Value::Undefined
            }
            "replaceChild" => {
                let old = arg(args, 1);
                if let (Some(new), Some(o)) = (node_of(&a0), node_of(&old))
                    && self.dom.borrow().parent(o) == Some(n)
                    && new != o
                {
                    self.insert(n, &[new], Some(o));
                    self.remove_node(o);
                }
                old
            }
            "removeChild" => {
                if let Some(c) = node_of(&a0)
                    && self.dom.borrow().parent(c) == Some(n)
                {
                    self.remove_node(c);
                }
                a0
            }
            "remove" => {
                self.remove_node(n);
                Value::Undefined
            }
            "insertAdjacentHTML" | "insertAdjacentElement" => {
                let position = s0.to_ascii_lowercase();
                let (parent, before) = {
                    let dom = self.dom.borrow();
                    let parent = dom.parent(n);
                    let next = parent.and_then(|p| dom.children(p).iter().skip_while(|&&c| c != n).nth(1).copied());
                    match position.as_str() {
                        "beforebegin" => (parent, Some(n)),
                        "afterbegin" => (Some(n), dom.children(n).first().copied()),
                        "beforeend" => (Some(n), None),
                        "afterend" => (parent, next),
                        _ => (None, None),
                    }
                };
                let other = arg(args, 1);
                let Some(parent) = parent else { return Ok(Value::Null) };
                if name == "insertAdjacentElement" {
                    if let Some(c) = node_of(&other) {
                        self.insert(parent, &[c], before);
                    }
                    other
                } else {
                    let html = it.to_str(&other)?;
                    let nodes = {
                        let mut dom = self.dom.borrow_mut();
                        if dom.nodes.len() >= MAX_NODES {
                            return Ok(Value::Undefined);
                        }
                        let svg = dom.closest(parent, "svg").is_some();
                        let temp = dom.create_element(if svg { "svg" } else { "div" });
                        dom.append_fragment(temp, &html)
                    };
                    self.insert(parent, &nodes, before);
                    Value::Undefined
                }
            }
            "cloneNode" => {
                let clone = {
                    let mut dom = self.dom.borrow_mut();
                    if dom.nodes.len() >= MAX_NODES {
                        return Ok(Value::Null);
                    }
                    let c = dom.clone_subtree(n);
                    if !a0.truthy() {
                        for k in dom.children(c).to_vec() {
                            dom.detach(k);
                        }
                    }
                    c
                };
                element_value(it, clone)
            }
            "getBoundingClientRect" => rect_value(it, self.rect(n))?,
            "getBBox" => {
                let mut r = self.rect(n);
                // SVG user space is approximated as stage pixels relative to the owning <svg>.
                let svg = self.dom.borrow().closest(n, "svg");
                if let Some(svg) = svg {
                    let origin = self.rect(svg);
                    r.x -= origin.x;
                    r.y -= origin.y;
                }
                rect_value(it, r)?
            }
            "getTotalLength" => Value::Num(path_length(&self.shape_path(n))),
            "getPointAtLength" => {
                let distance = it.to_number(&a0)?;
                let p = point_at(&self.shape_path(n), distance);
                let point = it.global("DOMPoint");
                it.construct(&point, &p.map(Value::Num))?
            }
            "getElementById" => {
                let found = {
                    let dom = self.dom.borrow();
                    dom.descendants(n).into_iter().find(|&c| dom.attr(c, "id") == Some(s0.as_str()))
                };
                opt_node(it, found)
            }
            "createSVGPoint" => {
                let point = it.global("DOMPoint");
                it.construct(&point, &[])?
            }
            "hasChildNodes" => Value::Bool(!self.dom.borrow().children(n).is_empty()),
            "getContext" => {
                if s0 == "2d" && self.dom.borrow().tag(n) == "canvas" {
                    it.host("canvas2d", n)
                } else {
                    Value::Null
                }
            }
            "dispatchEvent" => Value::Bool(true),
            "animate" => {
                let finished = self.thenable(it)?;
                let cancel = noop(it, "cancel");
                let pause = noop(it, "pause");
                let play = noop(it, "play");
                object(it, vec![("finished", finished), ("cancel", cancel), ("pause", pause), ("play", play)])?
            }
            _ => Value::Undefined,
        })
    }

    /// An already-resolved promise: the script `Promise` when available.
    fn thenable(&self, it: &mut Interp) -> R {
        let promise = it.global("Promise");
        if !promise.is_nullish() {
            let resolve = it.get(&promise, "resolve")?;
            if resolve.is_function() {
                return it.call(&resolve, &promise, &[]);
            }
        }
        let then = it.native("then", |it, this, args| {
            if let Some(f) = args.first().filter(|f| f.is_function()) {
                it.queue_job(f.clone(), Vec::new());
            }
            Ok(this.clone())
        });
        object(it, vec![("then", then)])
    }

    fn elements_by(&self, scope: NodeId, name: &str, class: bool) -> Vec<NodeId> {
        let dom = self.dom.borrow();
        dom.descendants(scope)
            .into_iter()
            .filter(|&n| {
                if class {
                    let have = dom.classes(n);
                    let mut want = name.split_ascii_whitespace().peekable();
                    want.peek().is_some() && want.all(|w| have.contains(&w))
                } else {
                    dom.is_element(n) && (name == "*" || dom.tag(n).eq_ignore_ascii_case(name))
                }
            })
            .collect()
    }

    /// The `#fragment` holding a template's children, created on first access.
    fn template_content(&self, n: NodeId) -> NodeId {
        let mut dom = self.dom.borrow_mut();
        let children = dom.children(n).to_vec();
        if let Some(&f) = children.first().filter(|&&c| dom.tag(c) == "#fragment") {
            return f;
        }
        let fragment = dom.create_element("#fragment");
        for c in children {
            dom.insert_before(fragment, c, None);
        }
        dom.insert_before(n, fragment, None);
        fragment
    }

    /// `SVGAnimatedTransformList` with a read-only `baseVal`.
    fn transform_list(&self, it: &mut Interp, n: NodeId) -> R {
        let text = self.attr_get(n, "transform").unwrap_or_default();
        let m = svg_matrix(&text);
        let consolidate = it.native("consolidate", move |it, _, _| {
            let Some(m) = m else { return Ok(Value::Null) };
            let fields = ["a", "b", "c", "d", "e", "f"].into_iter().zip(m.map(Value::Num)).collect();
            let matrix = object(it, fields)?;
            object(it, vec![("matrix", matrix)])
        });
        let count = Value::Num(text.matches('(').count() as f64);
        let base = object(it, vec![("consolidate", consolidate), ("numberOfItems", count.clone()), ("length", count)])?;
        object(it, vec![("baseVal", base)])
    }

    fn element_get(&self, it: &mut Interp, n: NodeId, key: &str) -> Result<Option<Value>, JsError> {
        if ELEMENT_METHODS.contains(&key) {
            let name = key.to_string();
            return Ok(Some(self.bound(it, key, move |h, it, args| h.element_method(it, n, &name, args))));
        }
        let string = |s: &str| Value::str(s);
        let num = Value::Num;
        let value = match key {
            "id" => string(&self.attr_get(n, "id").unwrap_or_default()),
            "className" => string(&self.attr_get(n, "class").unwrap_or_default()),
            "src" | "href" | "value" | "alt" | "type" => string(&self.attr_get(n, key).unwrap_or_default()),
            "width" | "height" => match self.attr_get(n, key).and_then(|v| v.trim().parse().ok()) {
                Some(v) => num(v),
                None => num(if key == "width" { self.rect(n).width } else { self.rect(n).height }.round()),
            },
            "tagName" | "nodeName" | "localName" | "nodeType" => {
                let dom = self.dom.borrow();
                let (kind, name) = match dom.nodes.get(n).map(|x| &x.kind) {
                    Some(NodeKind::Element(e)) if e.tag == "#fragment" => (11.0, "#document-fragment".to_string()),
                    Some(NodeKind::Element(e)) => {
                        let upper = key != "localName" && dom.closest(n, "svg").is_none();
                        (1.0, if upper { e.raw_tag.to_ascii_uppercase() } else { e.raw_tag.clone() })
                    }
                    Some(NodeKind::Comment(_)) => (8.0, "#comment".to_string()),
                    _ => (3.0, "#text".to_string()),
                };
                if key == "nodeType" { num(kind) } else { string(&name) }
            }
            "textContent" | "innerText" => string(&self.text_get(n)),
            "nodeValue" | "data" if !self.dom.borrow().is_element(n) => string(&self.text_get(n)),
            "innerHTML" => string(&self.overlaid(n, "text").unwrap_or_else(|| self.dom.borrow().inner_html(n))),
            "outerHTML" => string(&self.dom.borrow().outer_html(n)),
            "style" => it.host("style", n),
            "classList" => it.host("classList", n),
            "dataset" => it.host("dataset", n),
            "ownerDocument" => it.host("document", 0),
            "content" if self.dom.borrow().tag(n) == "template" => {
                let fragment = self.template_content(n);
                element_value(it, fragment)
            }
            "ownerSVGElement" | "viewportElement" => {
                let svg = {
                    let dom = self.dom.borrow();
                    dom.parent(n).and_then(|p| dom.closest(p, "svg"))
                };
                opt_node(it, svg)
            }
            "transform" if self.dom.borrow().closest(n, "svg").is_some() => self.transform_list(it, n)?,
            "viewBox" if self.dom.borrow().tag(n) == "svg" => {
                let text = self.attr_get(n, "viewBox").unwrap_or_default();
                let v: Vec<f64> = text
                    .split([' ', ',', '\n', '\t'])
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse().ok())
                    .collect();
                let fields = ["x", "y", "width", "height"].into_iter().enumerate();
                let fields = fields.map(|(i, k)| (k, num(v.get(i).copied().unwrap_or(0.0)))).collect();
                let base = object(it, fields)?;
                object(it, vec![("baseVal", base)])?
            }
            "isConnected" => Value::Bool(self.dom.borrow().is_attached(n)),
            "parentNode" | "parentElement" => {
                let parent = self.dom.borrow().parent(n);
                match parent {
                    Some(0) if key == "parentNode" => Some(it.host("document", 0)),
                    Some(0) => None,
                    p => p.map(|p| element_value(it, p)),
                }
                .unwrap_or(Value::Null)
            }
            "children" => {
                let c = self.dom.borrow().child_elements(n);
                node_array(it, c)
            }
            "childNodes" => {
                let c = self.dom.borrow().children(n).to_vec();
                node_array(it, c)
            }
            "childElementCount" => num(self.dom.borrow().child_elements(n).len() as f64),
            "firstChild" | "lastChild" | "firstElementChild" | "lastElementChild" => {
                let found = {
                    let dom = self.dom.borrow();
                    let c = dom.children(n).iter().copied();
                    let mut c = c.filter(|&c| !key.contains("Element") || dom.is_element(c));
                    if key.starts_with("first") { c.next() } else { c.next_back() }
                };
                opt_node(it, found)
            }
            "nextSibling" | "previousSibling" | "nextElementSibling" | "previousElementSibling" => {
                let found = {
                    let dom = self.dom.borrow();
                    let siblings = dom.parent(n).map_or(&[][..], |p| dom.children(p));
                    let ok = |c: &&NodeId| !key.contains("Element") || dom.is_element(**c);
                    if key.starts_with("next") {
                        siblings.iter().skip_while(|&&c| c != n).skip(1).find(ok).copied()
                    } else {
                        siblings.iter().rev().skip_while(|&&c| c != n).skip(1).find(ok).copied()
                    }
                };
                opt_node(it, found)
            }
            "offsetWidth" | "clientWidth" | "scrollWidth" => num(self.rect(n).width.round()),
            "offsetHeight" | "clientHeight" | "scrollHeight" => num(self.rect(n).height.round()),
            "offsetLeft" | "offsetTop" => {
                let parent = self.dom.borrow().parent(n).filter(|&p| p != 0);
                let (own, base) = (self.rect(n), parent.map(|p| self.rect(p)));
                let v = if key == "offsetLeft" {
                    own.x - base.map_or(0.0, |b| b.x)
                } else {
                    own.y - base.map_or(0.0, |b| b.y)
                };
                num(v.round())
            }
            "offsetParent" => {
                let parent = self.dom.borrow().parent(n).filter(|&p| p != 0);
                opt_node(it, parent)
            }
            _ => return Ok(None),
        };
        Ok(Some(value))
    }

    fn document_get(&self, it: &mut Interp, key: &str) -> Result<Option<Value>, JsError> {
        let first = |tag: &str| self.dom.borrow().query_selector(0, tag);
        let value = match key {
            "getElementById" | "querySelector" | "querySelectorAll" | "getElementsByClassName"
            | "getElementsByTagName" | "createElement" | "createElementNS" | "createTextNode"
            | "createDocumentFragment" | "importNode" | "adoptNode" | "addEventListener" | "removeEventListener"
            | "dispatchEvent" => {
                let name = key.to_string();
                self.bound(it, key, move |h, it, args| h.document_method(it, &name, args))
            }
            "insertBefore" | "appendChild" | "append" | "prepend" | "removeChild" | "replaceChild" | "contains" => {
                let name = key.to_string();
                self.bound(it, key, move |h, it, args| h.element_method(it, 0, &name, args))
            }
            "defaultView" => it.window(),
            "body" | "head" => {
                let n = first(key);
                opt_node(it, n)
            }
            "documentElement" => {
                let n = first("html").or_else(|| self.dom.borrow().child_elements(0).first().copied());
                opt_node(it, n)
            }
            "currentScript" => opt_node(it, self.current_script.get()),
            "title" => Value::str(&first("title").map_or_else(String::new, |t| self.text_get(t))),
            "readyState" => Value::str("complete"),
            "nodeType" => Value::Num(9.0),
            "fonts" => {
                let ready = self.thenable(it)?;
                let load = self.bound(it, "load", |h, it, _| h.thenable(it));
                let check = it.native("check", |_, _, _| Ok(Value::Bool(true)));
                let add = noop(it, "add");
                object(it, vec![("ready", ready), ("load", load), ("check", check), ("add", add)])?
            }
            _ => return Ok(None),
        };
        Ok(Some(value))
    }

    fn document_method(&self, it: &mut Interp, name: &str, args: &[Value]) -> R {
        if name == "addEventListener" {
            self.listen(args);
            return Ok(Value::Undefined);
        }
        let a0 = arg(args, 0);
        if matches!(name, "importNode" | "adoptNode") {
            return match node_of(&a0) {
                Some(n) if name == "importNode" => self.element_method(it, n, "cloneNode", args.get(1..).unwrap_or(&[])),
                _ => Ok(a0),
            };
        }
        let s0 = it.to_str(&a0)?;
        Ok(match name {
            "getElementById" => {
                let n = self.dom.borrow().element_by_id(&s0);
                opt_node(it, n)
            }
            "querySelector" => {
                let n = self.dom.borrow().query_selector(0, &s0);
                opt_node(it, n)
            }
            "querySelectorAll" => {
                let n = self.dom.borrow().query_selector_all(0, &s0);
                node_array(it, n)
            }
            "getElementsByClassName" | "getElementsByTagName" => {
                let n = self.elements_by(0, &s0, name == "getElementsByClassName");
                node_array(it, n)
            }
            "createElement" | "createElementNS" | "createTextNode" | "createDocumentFragment" => {
                let text = if name == "createElementNS" { it.to_str(&arg(args, 1))? } else { s0 };
                let n = {
                    let mut dom = self.dom.borrow_mut();
                    if dom.nodes.len() >= MAX_NODES {
                        return Err(JsError::new("RangeError: too many DOM nodes"));
                    }
                    match name {
                        "createTextNode" => dom.create_text(&text),
                        "createDocumentFragment" => dom.create_element("#fragment"),
                        _ => dom.create_element(&text),
                    }
                };
                element_value(it, n)
            }
            "dispatchEvent" => Value::Bool(true),
            _ => Value::Undefined,
        })
    }

    fn class_list_get(&self, it: &mut Interp, n: NodeId, key: &str) -> Result<Option<Value>, JsError> {
        let attr = self.attr_get(n, "class").unwrap_or_default();
        let classes: Vec<&str> = attr.split_ascii_whitespace().collect();
        Ok(Some(match key {
            "length" => Value::Num(classes.len() as f64),
            "value" => Value::str(&attr),
            "add" | "remove" | "toggle" | "contains" | "replace" => {
                let op = key.to_string();
                self.bound(it, key, move |h, it, args| h.class_list_method(it, n, &op, args))
            }
            "forEach" | "@@iterator" => {
                let items = classes.iter().map(|c| Value::str(c)).collect();
                let array = it.new_array(items);
                let member = it.get(&array, key)?;
                it.native(key, move |it, _, args| it.call(&member, &array, args))
            }
            _ => match key.parse::<usize>().ok().and_then(|i| classes.get(i)) {
                Some(c) => Value::str(c),
                None => return Ok(None),
            },
        }))
    }

    fn class_list_method(&self, it: &mut Interp, n: NodeId, op: &str, args: &[Value]) -> R {
        let names = args.iter().map(|a| it.to_str(a)).collect::<Result<Vec<_>, _>>()?;
        let attr = self.attr_get(n, "class").unwrap_or_default();
        let mut classes: Vec<String> = attr.split_ascii_whitespace().map(str::to_string).collect();
        let first = names.first().cloned().unwrap_or_default();
        let has = classes.contains(&first);
        let mut result = Value::Undefined;
        match op {
            "contains" => return Ok(Value::Bool(has)),
            "add" => {
                for c in names {
                    if !classes.contains(&c) {
                        classes.push(c);
                    }
                }
            }
            "remove" => classes.retain(|c| !names.contains(c)),
            "toggle" => {
                let want = args.get(1).map_or(!has, Value::truthy);
                if want && !has {
                    classes.push(first);
                } else if !want {
                    classes.retain(|c| *c != first);
                }
                result = Value::Bool(want);
            }
            _ => {
                let next = names.get(1).cloned().unwrap_or_default();
                for c in classes.iter_mut().filter(|c| **c == first) {
                    c.clone_from(&next);
                }
                result = Value::Bool(has);
            }
        }
        let joined = classes.join(" ");
        if joined != attr {
            self.attr_set(n, "class", &joined);
        }
        Ok(result)
    }

    fn style_member(&self, it: &mut Interp, n: NodeId, key: &str, computed: bool) -> R {
        Ok(match key {
            "getPropertyValue" | "setProperty" | "removeProperty" | "getPropertyPriority" => {
                let op = key.to_string();
                self.bound(it, key, move |h, it, args| {
                    let prop = it.to_str(&arg(args, 0))?;
                    let prop = if prop.starts_with("--") { prop } else { prop.to_ascii_lowercase() };
                    let read = || if computed { h.computed(n, &prop) } else { h.style_get(n, &prop) };
                    Ok(match op.as_str() {
                        "getPropertyValue" => Value::str(&read()),
                        "setProperty" if !computed => {
                            let v = arg(args, 1);
                            let v = if v.is_nullish() { String::new() } else { it.to_str(&v)? };
                            h.style_set(n, &prop, &v);
                            Value::Undefined
                        }
                        "removeProperty" if !computed => {
                            let old = read();
                            h.style_set(n, &prop, "");
                            Value::str(&old)
                        }
                        _ => Value::str(""),
                    })
                })
            }
            "cssText" => Value::str(&self.attr_get(n, "style").unwrap_or_default()),
            _ if computed => Value::str(&self.computed(n, &kebab(key))),
            _ => Value::str(&self.style_get(n, &kebab(key))),
        })
    }

    fn canvas_get(&self, it: &mut Interp, key: &str) -> Result<Option<Value>, JsError> {
        Ok(Some(match key {
            "measureText" => {
                let me = self.me.clone();
                it.native(key, move |it, this, args| {
                    let text = it.to_str(&arg(args, 0))?;
                    let font = it.get(this, "font")?;
                    let font = if font.is_nullish() { String::new() } else { it.to_str(&font)? };
                    let width = me.upgrade().map_or(0.0, |h| h.text_width(&text, &font));
                    object(it, vec![("width", Value::Num(width))])
                })
            }
            "createLinearGradient" | "createRadialGradient" | "createConicGradient" | "createPattern" => {
                it.native(key, |it, _, _| {
                    let stop = noop(it, "addColorStop");
                    object(it, vec![("addColorStop", stop)])
                })
            }
            "getImageData" | "createImageData" => it.native(key, |it, _, _| {
                let data = it.new_array(Vec::new());
                object(it, vec![("data", data)])
            }),
            _ if CANVAS_NOOPS.contains(&key) => noop(it, key),
            _ => return Ok(None),
        }))
    }

    /// Width of `text` in a CSS `font` shorthand such as `italic 700 48px Inter`.
    fn text_width(&self, text: &str, font: &str) -> f64 {
        let mut raw = std::collections::BTreeMap::new();
        let (mut size, mut weight, mut family) = (10.0, "400".to_string(), "sans-serif".to_string());
        let mut words = font.split_whitespace();
        for w in words.by_ref() {
            if let Some((px, _)) = w.split_once("px") {
                size = px.parse().unwrap_or(size);
                break;
            }
            match w {
                "bold" => weight = "700".into(),
                _ if w.parse::<u32>().is_ok() => weight = w.into(),
                _ => {}
            }
        }
        let rest = words.collect::<Vec<_>>().join(" ");
        if !rest.is_empty() {
            family = rest;
        }
        raw.insert("font-size".to_string(), format!("{size}px"));
        raw.insert("font-weight".to_string(), weight);
        raw.insert("font-family".to_string(), family);
        let style = crate::css::cascade::computed_from_raw(&raw, self.env.viewport);
        crate::css::text::measure_text(text, &style)
    }
}

impl HostHooks for DomHost {
    fn get(&self, it: &mut Interp, class: &'static str, id: usize, key: &str) -> Result<Option<Value>, JsError> {
        match class {
            "element" => self.element_get(it, id, key),
            "document" => self.document_get(it, key),
            "style" => self.style_member(it, id, key, false).map(Some),
            "computed" => self.style_member(it, id, key, true).map(Some),
            "classList" => self.class_list_get(it, id, key),
            "dataset" => Ok(self.attr_get(id, &format!("data-{}", kebab(key))).map(|v| Value::str(&v))),
            "canvas2d" => self.canvas_get(it, key),
            _ => Ok(None),
        }
    }

    fn set(&self, it: &mut Interp, class: &'static str, id: usize, key: &str, value: &Value) -> Result<bool, JsError> {
        if !matches!(class, "element" | "style" | "classList" | "dataset" | "document" | "computed") {
            return Ok(false);
        }
        if key.starts_with("on") && class == "element" {
            return Ok(true);
        }
        let handled = match (class, key) {
            ("computed", _) => true,
            ("element", "textContent" | "innerText" | "nodeValue" | "data") => {
                let s = if value.is_nullish() { String::new() } else { it.to_str(value)? };
                self.text_set(id, &s);
                true
            }
            ("element", "innerHTML") => {
                let s = it.to_str(value)?;
                self.set_inner_html(id, &s);
                true
            }
            ("element", "id" | "src" | "href" | "value" | "width" | "height" | "alt" | "type" | "className") => {
                let s = it.to_str(value)?;
                self.attr_set(id, if key == "className" { "class" } else { key }, &s);
                true
            }
            ("element", "style") | ("style", "cssText") => {
                let s = it.to_str(value)?;
                self.attr_set(id, "style", &s);
                true
            }
            ("style", _) => {
                let s = if value.is_nullish() { String::new() } else { it.to_str(value)? };
                self.style_set(id, &kebab(key), &s);
                true
            }
            ("dataset", _) => {
                let s = it.to_str(value)?;
                self.attr_set(id, &format!("data-{}", kebab(key)), &s);
                true
            }
            ("document", "title") => true,
            _ => false,
        };
        Ok(handled)
    }
}

/// Browser globals that need no access to the DOM.
const PRELUDE: &str = r#"
window.Event = class Event {
    constructor(type, init) {
        this.type = type;
        this.bubbles = !!(init && init.bubbles);
        this.detail = init ? init.detail : null;
    }
    preventDefault() {}
    stopPropagation() {}
};
window.CustomEvent = class CustomEvent extends window.Event {};
window.ResizeObserver = class ResizeObserver { observe() {} unobserve() {} disconnect() {} };
window.MutationObserver = class MutationObserver { observe() {} disconnect() {} takeRecords() { return []; } };
window.IntersectionObserver = class IntersectionObserver { observe() {} unobserve() {} disconnect() {} };
window.localStorage = { getItem() { return null; }, setItem() {}, removeItem() {}, clear() {} };
window.sessionStorage = window.localStorage;
window.location = { href: "file:///index.html", search: "", hash: "", pathname: "/index.html", origin: "null",
    protocol: "file:", host: "", hostname: "" };
window.navigator = { userAgent: "hyperframes-bridge", language: "en-US", languages: ["en-US"], platform: "" };
window.CSS = { escape(s) {
    let out = "";
    for (const c of String(s)) out += /[A-Za-z0-9_\-]/.test(c) || c.charCodeAt(0) > 127 ? c : "\\" + c;
    return out;
}, supports() { return false; } };
window.XMLSerializer = class XMLSerializer { serializeToString(node) { return node.outerHTML; } };
window.DOMPoint = class DOMPoint {
    constructor(x, y) { this.x = x || 0; this.y = y || 0; }
    matrixTransform(m) {
        return new window.DOMPoint(m.a * this.x + m.c * this.y + m.e, m.b * this.x + m.d * this.y + m.f);
    }
};
window.URLSearchParams = class URLSearchParams {
    constructor(init) {
        const text = typeof init === "string" ? init.replace(/^\?/, "") : "";
        this.list = text.split("&").filter((s) => s).map((s) => {
            const i = s.indexOf("=");
            return i < 0 ? [s, ""] : [s.slice(0, i), s.slice(i + 1)];
        });
    }
    get(name) { const e = this.list.find((e) => e[0] === name); return e ? e[1] : null; }
    has(name) { return this.list.some((e) => e[0] === name); }
};
if (!window.__timelines) window.__timelines = {};
"#;

/// Installs hooks and every browser global (`document`, `getComputedStyle`, `requestAnimationFrame`, `fetch`, ...).
pub fn install(it: &mut Interp, host: &Rc<DomHost>) {
    it.hooks = Some(host.clone());
    let document = it.host("document", 0);
    it.set_global("document", document);
    let (w, h) = host.env.viewport;
    for (name, v) in [("innerWidth", w), ("innerHeight", h), ("devicePixelRatio", 1.0), ("scrollX", 0.0), ("scrollY", 0.0)] {
        it.set_global(name, Value::Num(v));
    }
    for name in ["HTMLElement", "Element", "SVGElement", "Node"] {
        let f = it.native(name, |_, _, _| Err(JsError::new("TypeError: Illegal constructor")));
        let tagged = it.set(&f, "@@hostClass", Value::str("element"));
        if let Err(e) = tagged {
            host.diagnose("script-install", e.to_string());
        }
        it.set_global(name, f);
    }
    let style = host.bound(it, "getComputedStyle", |_, it, args| {
        node_of(&arg(args, 0))
            .map(|n| it.host("computed", n))
            .ok_or_else(|| JsError::new("TypeError: getComputedStyle expects an Element"))
    });
    it.set_global("getComputedStyle", style);
    let raf = host.bound(it, "requestAnimationFrame", |h, it, args| {
        let used = h.frames.get();
        let f = arg(args, 0);
        if used < MAX_FRAMES && f.is_function() {
            h.frames.set(used + 1);
            it.queue_job(f, vec![Value::Num(0.0)]);
        }
        Ok(Value::Num(f64::from(used) + 1.0))
    });
    it.set_global("requestAnimationFrame", raf);
    for name in ["cancelAnimationFrame", "removeEventListener", "scrollTo"] {
        let f = noop(it, name);
        it.set_global(name, f);
    }
    let listen = host.bound(it, "addEventListener", |h, _, args| {
        h.listen(args);
        Ok(Value::Undefined)
    });
    it.set_global("addEventListener", listen);
    let dispatch = it.native("dispatchEvent", |_, _, _| Ok(Value::Bool(true)));
    it.set_global("dispatchEvent", dispatch);
    let media = it.native("matchMedia", |it, _, args| {
        let query = arg(args, 0);
        let add = noop(it, "addEventListener");
        let listener = noop(it, "addListener");
        object(it, vec![
            ("matches", Value::Bool(false)),
            ("media", query),
            ("addEventListener", add),
            ("addListener", listener),
        ])
    });
    it.set_global("matchMedia", media);
    for name in ["fetch", "XMLHttpRequest"] {
        let f = it.native(name, |_, _, _| Err(JsError::new("TypeError: network access is not available")));
        it.set_global(name, f);
    }
    if let Err(e) = it.eval_script(PRELUDE).and_then(|_| install_hyperframes(it, host)) {
        host.diagnose("script-install", e.to_string());
    }
}

fn install_hyperframes(it: &mut Interp, host: &Rc<DomHost>) -> R {
    let variables = host.env.variables.clone();
    let get = it.native("getVariables", move |it, _, _| {
        from_json(it, &serde_json::Value::Object(variables.clone().into_iter().collect()))
    });
    let fit = host.bound(it, "fitTextFontSize", |h, it, args| {
        let text = it.to_str(&arg(args, 0))?;
        let options = arg(args, 1);
        let mut read = |key: &str, default: f64| -> Result<f64, JsError> {
            if options.is_nullish() {
                return Ok(default);
            }
            let v = it.get(&options, key)?;
            Ok(if v.is_nullish() { default } else { it.to_number(&v)? })
        };
        let base = read("baseFontSize", 78.0)?;
        let min = read("minFontSize", 42.0)?;
        let step = read("step", 2.0)?.max(0.5);
        let max_width = read("maxWidth", 1600.0)?;
        let weight = read("fontWeight", 900.0)?;
        let family = if options.is_nullish() { Value::Undefined } else { it.get(&options, "fontFamily")? };
        let family = if family.is_nullish() { "Outfit".to_string() } else { it.to_str(&family)? };
        let mut size = base.min(4096.0);
        let mut fits = false;
        while size >= min && size > 0.0 {
            if h.text_width(&text, &format!("{weight} {size}px {family}")) <= max_width {
                fits = true;
                break;
            }
            size -= step;
        }
        object(it, vec![("fontSize", Value::Num(if fits { size } else { min })), ("fits", Value::Bool(fits))])
    });
    let existing = it.global("__hyperframes");
    let api = if existing.is_nullish() { it.new_object() } else { existing };
    it.set(&api, "getVariables", get)?;
    it.set(&api, "fitTextFontSize", fit)?;
    it.set_global("__hyperframes", api);
    Ok(Value::Undefined)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(html: &str, script: &str) -> (Rc<DomHost>, Interp, Value) {
        let env = ScriptEnv {
            viewport: (1920.0, 1080.0),
            fps: 30.0,
            duration: 0.0,
            variables: [("title".to_string(), serde_json::json!("Hi"))].into_iter().collect(),
            computed: Rc::new(|_, _, _| None),
            rect: Rc::new(|_, _| None),
            timeline_offset: Rc::new(|_| 0.0),
        };
        let host = DomHost::new(Dom::parse(html), env);
        let mut it = Interp::new(1_000_000);
        install(&mut it, &host);
        let out = it.eval_script(script).unwrap();
        (host, it, out)
    }

    #[test]
    fn dom_mutation_and_inline_style() {
        let (host, _, out) = run(
            "<div id=a style='color: red; top: 1px'></div>",
            "const a = document.getElementById('a'); a.style.backgroundColor = 'blue'; a.style.top = '';
             a.classList.add('x', 'y'); const s = document.createElement('span');
             s.textContent = window.__hyperframes.getVariables().title; a.appendChild(s);
             (a instanceof HTMLElement) + a.innerHTML + a.className",
        );
        assert_eq!(out.to_js_string(), "true<span>Hi</span>x y");
        let dom = host.dom.borrow();
        let a = dom.element_by_id("a").unwrap();
        assert_eq!(dom.attr(a, "style"), Some("color: red; background-color: blue"));
    }

    #[test]
    fn sampling_logs_writes_without_mutating() {
        let (host, mut it, _) = run("<p id=p>old</p>", "const p = document.getElementById('p');");
        *host.writes.borrow_mut() = Some(Vec::new());
        let out = it.eval_script("p.textContent = 'new'; p.style.transform = 'translateX(5px)'; p.textContent");
        assert_eq!(out.unwrap().to_js_string(), "new");
        let writes = host.writes.borrow_mut().take().unwrap();
        assert!(writes.iter().any(|w| w.property == "x" && w.value == serde_json::json!(5.0)));
        assert_eq!(it.eval_script("p.textContent").unwrap().to_js_string(), "old");
    }
}
