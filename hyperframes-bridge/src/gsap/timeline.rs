//! Tweens, timelines, position parameters, staggers, and lowering to tracks.
//!
//! Every tween/timeline is an arena entry ([`Anim`]); the script-visible object is a plain object whose hidden
//! `@@anim` property is the arena index. Tweens are reduced to per-property [`Piece`]s at creation; lowering maps
//! each piece through its ancestors' repeat/yoyo/timeScale onto absolute time and resolves start values in play order.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use serde_json::Value as J;

use super::dom_host::{DomHost, DomWrite, resolve_nodes};
use super::ease::Ease;
use crate::anim::{TrackMap, canonical_property, interpolate};
use crate::api::HfKeyframeSpec;
use crate::css::color::{format_color, parse_color};
use crate::dom::NodeId;
use crate::js::{Interp, JsError, ObjRef, Object, ObjectKind, Value};

type R<T = Value> = Result<T, JsError>;

/// Upper bound on lowered property segments, against pathological repeats.
const MAX_INSTANCES: usize = 60_000;
const EPS: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Tgt {
    Node(NodeId),
    /// Index into [`Runtime::objs`].
    Obj(usize),
}

#[derive(Clone, Debug)]
enum Val {
    Abs(J),
    /// `+=` / `-=`.
    Add(f64),
    Mul(f64),
}

type PostFn = Rc<dyn Fn(&mut Interp, J) -> J>;

/// One property animated over `u0..u1` seconds of a tween iteration.
#[derive(Clone)]
struct Piece {
    tgt: Tgt,
    prop: String,
    u0: f64,
    u1: f64,
    from: Option<Val>,
    to: Option<Val>,
    ease: Rc<Ease>,
    /// Plays end-to-start (yoyo iterations of an individually repeated stagger).
    rev: bool,
    /// Index of the piece whose resolved endpoints are reused.
    same_as: Option<usize>,
    /// `snap` / `modifiers`: forces per-frame sampling.
    post: Option<PostFn>,
}

#[derive(Default)]
struct Anim {
    timeline: bool,
    parent: Option<usize>,
    children: Vec<usize>,
    labels: Vec<(String, f64)>,
    recent: Option<usize>,
    start: f64,
    delay: f64,
    dur: f64,
    scale: f64,
    repeat: f64,
    repeat_delay: f64,
    yoyo: bool,
    yoyo_ease: Option<Rc<Ease>>,
    reversed: bool,
    paused: bool,
    killed: bool,
    cursor: f64,
    pieces: Vec<Piece>,
    targets: Vec<Value>,
    vars: Value,
    callbacks: Vec<(String, Value, Vec<Value>)>,
    js: Value,
}

/// Resolved, non-overlapping piece of a property track in absolute seconds.
#[derive(Clone)]
struct Seg {
    t0: f64,
    t1: f64,
    v0: J,
    v1: J,
    ease: Rc<Ease>,
}

impl Seg {
    fn at(&self, t: f64) -> J {
        if t >= self.t1 || self.t1 - self.t0 < EPS {
            return self.v1.clone();
        }
        let p = self.ease.eval(((t - self.t0) / (self.t1 - self.t0)).clamp(0.0, 1.0));
        interpolate(&self.v0, &self.v1, p).unwrap_or_else(|| self.v0.clone())
    }
}

#[derive(Default)]
struct Track {
    base: J,
    segs: Vec<Seg>,
}

impl Track {
    fn at(&self, t: f64) -> J {
        let i = self.segs.partition_point(|s| s.t0 <= t);
        i.checked_sub(1).and_then(|i| self.segs.get(i)).map_or_else(|| self.base.clone(), |s| s.at(t))
    }

    /// Later tweens win from their start onwards.
    fn push(&mut self, seg: Seg) {
        while self.segs.last().is_some_and(|s| s.t0 >= seg.t0 - EPS && s.t1 > seg.t0 + EPS) {
            self.segs.pop();
        }
        if let Some(last) = self.segs.last_mut()
            && last.t1 > seg.t0 + EPS
        {
            let cut = (seg.t0 - last.t0) / (last.t1 - last.t0);
            let end = last.at(seg.t0);
            if !matches!(*last.ease, Ease::Linear | Ease::Hold) {
                let e = last.ease.eval(cut);
                last.ease = if e.abs() < EPS {
                    Rc::new(Ease::Hold)
                } else {
                    let at = |i: u32| (f64::from(i) / 24.0, last.ease.eval(cut * f64::from(i) / 24.0) / e);
                    Rc::new(Ease::Points((0..=24).map(at).collect()))
                };
            }
            last.t1 = seg.t0;
            last.v1 = end;
        }
        self.segs.push(seg);
    }

    fn keys(&self, prop: &str) -> Vec<HfKeyframeSpec> {
        let mut out: Vec<HfKeyframeSpec> = Vec::new();
        let mut key = |time: f64, value: &J, easing: &str| {
            let time = (time * 1e6).round() / 1e6;
            out.push(HfKeyframeSpec { property: prop.into(), time, value: value.clone(), easing: easing.into() });
        };
        let mut cur = (0.0, self.base.clone());
        match self.segs.first() {
            Some(s) if s.t0 <= EPS || same(&s.v0, &self.base) => {
                cur = (s.t0, s.v0.clone());
                key(s.t0, &s.v0, "none");
            }
            _ => key(0.0, &self.base, "none"),
        }
        for s in &self.segs {
            if !same(&cur.1, &s.v0) || (s.t0 - cur.0 > EPS && s.t1 - s.t0 > EPS) {
                key(s.t0, &s.v0, "hold");
            }
            if s.t1 - s.t0 <= EPS {
                if !same(&s.v0, &s.v1) {
                    key(s.t1, &s.v1, "hold");
                }
            } else {
                let hold = matches!(prop, "visible" | "text") || interpolate(&s.v0, &s.v1, 0.5).is_none();
                key(s.t1, &s.v1, &if hold { "hold".into() } else { s.ease.to_css_or_gsap_string() });
            }
            cur = (s.t1, s.v1.clone());
        }
        out
    }
}

fn same(a: &J, b: &J) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-9,
        _ => a == b,
    }
}

fn num(v: f64) -> J {
    J::from(if v.is_finite() { (v * 1e6).round() / 1e6 } else { 0.0 })
}

fn is_color(p: &str) -> bool {
    p == "color" || p == "fill" || p == "stroke" || p.ends_with("Color")
}

fn default_value(prop: &str, like: Option<&J>) -> J {
    match prop {
        "scaleX" | "scaleY" | "opacity" | "visible" | "volume" => num(1.0),
        "filter" | "clipPath" | "boxShadow" => "none".into(),
        "text" => "".into(),
        _ if like.is_some_and(|v| !v.is_number()) => like.cloned().unwrap_or_default(),
        _ => num(0.0),
    }
}

fn js_to_json(v: &Value) -> J {
    match v {
        Value::Num(n) => num(*n),
        Value::Bool(b) => (*b).into(),
        Value::Undefined | Value::Null => J::Null,
        v => v.to_js_string().into(),
    }
}

fn json_to_js(v: &J) -> Value {
    match v {
        J::Number(n) => Value::Num(n.as_f64().unwrap_or(0.0)),
        J::Bool(b) => Value::Bool(*b),
        J::String(s) => Value::str(s),
        _ => Value::Undefined,
    }
}

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or_default()
}

fn opt_num(v: &Value) -> Option<f64> {
    match v {
        Value::Num(n) => n.is_finite().then_some(*n),
        Value::Str(s) => s.trim().parse().ok().filter(|n: &f64| n.is_finite()),
        _ => None,
    }
}

fn is_plain(v: &Value) -> bool {
    matches!(v, Value::Obj(o) if matches!(o.borrow().kind, ObjectKind::Plain))
}

/// Tween vars that configure the tween rather than name an animated property.
const RESERVED: &[&str] = &[
    "duration",
    "delay",
    "ease",
    "stagger",
    "repeat",
    "repeatDelay",
    "repeatRefresh",
    "yoyo",
    "yoyoEase",
    "keyframes",
    "immediateRender",
    "overwrite",
    "onUpdate",
    "onUpdateParams",
    "onStart",
    "onStartParams",
    "onComplete",
    "onCompleteParams",
    "onRepeat",
    "onRepeatParams",
    "onReverseComplete",
    "onReverseCompleteParams",
    "onInterrupt",
    "onInterruptParams",
    "callbackScope",
    "id",
    "paused",
    "reversed",
    "data",
    "defaults",
    "lazy",
    "inherit",
    "snap",
    "modifiers",
    "startAt",
    "runBackwards",
    "scrollTrigger",
    "smoothChildTiming",
    "autoRemoveChildren",
    "force3D",
    "transformOrigin",
    "svgOrigin",
    "transformPerspective",
    "attr",
    "css",
    "motionPath",
    "drawSVG",
    "autoRound",
    "easeEach",
    "autoCSS",
    "clearProps",
    "timeScale",
    "roundProps",
    "parent",
];
const CALLBACKS: &[&str] = &["onStart", "onUpdate", "onRepeat", "onComplete"];

pub(super) struct Runtime {
    host: Rc<DomHost>,
    anims: RefCell<Vec<Anim>>,
    /// Values currently rendered by sets and immediate `from` tweens.
    state: RefCell<HashMap<(Tgt, String), J>>,
    objs: RefCell<Vec<ObjRef>>,
    tracks: RefCell<BTreeMap<(Tgt, String), Track>>,
    /// Composition time while callbacks are being sampled.
    now: Cell<Option<f64>>,
    seed: Cell<u64>,
    proto: RefCell<Value>,
    defaults: RefCell<Value>,
}

impl Runtime {
    pub(super) fn new(host: Rc<DomHost>) -> Rc<Self> {
        Rc::new(Self {
            host,
            anims: RefCell::default(),
            state: RefCell::default(),
            objs: RefCell::default(),
            tracks: RefCell::default(),
            now: Cell::new(None),
            seed: Cell::new(0x9E37_79B9_7F4A_7C15),
            proto: RefCell::default(),
            defaults: RefCell::default(),
        })
    }

    fn limit(&self) -> f64 {
        if self.host.env.duration > 0.0 { self.host.env.duration } else { 10.0 }
    }

    fn random(&self) -> f64 {
        let mut s = self.seed.get();
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.seed.set(s);
        (s >> 11) as f64 / (1u64 << 53) as f64
    }

    fn with<T: Default>(&self, id: usize, f: impl FnOnce(&mut Anim) -> T) -> T {
        self.anims.borrow_mut().get_mut(id).map(f).unwrap_or_default()
    }

    fn new_anim(&self, mut a: Anim) -> (usize, Value) {
        let id = self.anims.borrow().len();
        let mut o = Object::new(ObjectKind::Plain, Interp::object_ref(&self.proto.borrow()));
        o.put("@@anim", Value::Num(id as f64));
        o.put("vars", a.vars.clone());
        let js = Value::Obj(Rc::new(RefCell::new(o)));
        a.js = js.clone();
        self.anims.borrow_mut().push(a);
        (id, js)
    }

    /// Duration of one iteration.
    fn duration(&self, id: usize) -> f64 {
        let (timeline, dur, children) =
            self.with(id, |a| (a.timeline, a.dur, if a.timeline { a.children.clone() } else { Vec::new() }));
        if !timeline {
            return dur;
        }
        children.iter().map(|c| self.end(*c)).fold(0.0, f64::max)
    }

    fn total(&self, id: usize) -> f64 {
        let d = self.duration(id);
        let (rep, rd) = self.with(id, |a| (a.repeat, a.repeat_delay));
        if rep < 0.0 { self.limit().max(d) } else { d * (rep + 1.0) + rd * rep }
    }

    /// End in parent time.
    fn end(&self, id: usize) -> f64 {
        let (start, scale) = self.with(id, |a| (a.start, a.scale));
        start + self.total(id) / if scale > 0.0 { scale } else { 1.0 }
    }

    fn detach(&self, id: usize) {
        if let Some(p) = self.with(id, |a| a.parent.take()) {
            self.with(p, |a| a.children.retain(|c| *c != id));
        }
    }

    fn is_ancestor(&self, id: usize, mut of: usize) -> bool {
        loop {
            if id == of {
                return true;
            }
            match self.with(of, |a| a.parent) {
                Some(p) => of = p,
                None => return false,
            }
        }
    }

    fn insert(&self, tl: usize, child: usize, at: f64) {
        if self.is_ancestor(child, tl) {
            return;
        }
        self.detach(child);
        self.with(child, |a| {
            a.parent = Some(tl);
            a.start = at + a.delay;
        });
        self.with(tl, |a| {
            a.children.push(child);
            a.recent = Some(child);
        });
    }

    /// GSAP position parameter -> parent seconds.
    fn position(&self, tl: usize, v: &Value, child: Option<usize>) -> f64 {
        let end = self.duration(tl);
        let s = match v {
            Value::Num(n) if n.is_finite() => return n.max(0.0),
            Value::Str(s) => s.trim().to_string(),
            _ => return end,
        };
        if let Ok(n) = s.parse::<f64>()
            && !s.starts_with(['+', '-'])
        {
            return n.max(0.0);
        }
        let label = |n: &str| self.with(tl, |a| a.labels.iter().find(|l| l.0 == n).map(|l| l.1));
        if let Some(t) = label(&s) {
            return t;
        }
        let recent = self.with(tl, |a| a.recent);
        let child_total = child.map_or(0.0, |c| self.total(c));
        let amount = |s: &str, of: f64| {
            let s: String = s.chars().filter(|c| !c.is_whitespace() && *c != '=').collect();
            match s.strip_suffix('%') {
                Some(p) => p.parse::<f64>().unwrap_or(0.0) / 100.0 * of,
                None => s.parse::<f64>().unwrap_or(0.0),
            }
        };
        if let Some(rest) = s.strip_prefix(['<', '>']) {
            let anchor =
                recent.map_or(end, |r| if s.starts_with('<') { self.with(r, |a| a.start) } else { self.end(r) });
            let of = if rest.contains('=') { child_total } else { recent.map_or(0.0, |r| self.total(r)) };
            return (anchor + amount(rest, of)).max(0.0);
        }
        let (base, delta) = match s.find("+=").or_else(|| s.find("-=")) {
            Some(i) => (s.get(..i).unwrap_or(""), amount(s.get(i..).unwrap_or(""), child_total)),
            None => (s.as_str(), 0.0),
        };
        let base = base.trim();
        let anchor = if base.is_empty() {
            end
        } else {
            label(base).unwrap_or_else(|| {
                self.with(tl, |a| a.labels.push((base.to_string(), end)));
                end
            })
        };
        (anchor + delta).max(0.0)
    }

    fn target(&self, it: &mut Interp, v: &Value) -> Vec<Tgt> {
        match v {
            Value::Str(_) => resolve_nodes(it, &self.host, v, None).into_iter().map(Tgt::Node).collect(),
            Value::Obj(o) => {
                if let Some(("element", id)) = v.as_host() {
                    return vec![Tgt::Node(id)];
                }
                if let Some(a) = v.as_array() {
                    return a.iter().flat_map(|x| self.target(it, x)).collect();
                }
                let nodes = resolve_nodes(it, &self.host, v, None);
                if !nodes.is_empty() {
                    return nodes.into_iter().map(Tgt::Node).collect();
                }
                let class = v.as_host();
                if class.is_some_and(|(c, _)| c != "style") || v.is_function() || o.borrow().own("length").is_some() {
                    return Vec::new();
                }
                let mut objs = self.objs.borrow_mut();
                let i = objs.iter().position(|x| Rc::ptr_eq(x, o)).unwrap_or_else(|| {
                    objs.push(o.clone());
                    objs.len() - 1
                });
                vec![Tgt::Obj(i)]
            }
            _ => Vec::new(),
        }
    }

    fn target_js(&self, it: &mut Interp, t: Tgt) -> Value {
        match t {
            Tgt::Node(n) => it.host("element", n),
            Tgt::Obj(i) => self.objs.borrow().get(i).cloned().map_or(Value::Undefined, Value::Obj),
        }
    }

    /// Property value as rendered right now (at the sampled time inside callbacks).
    fn current(&self, it: &mut Interp, t: Tgt, prop: &str) -> Option<J> {
        let key = (t, prop.to_string());
        if let Some(now) = self.now.get()
            && let Some(tr) = self.tracks.borrow().get(&key)
        {
            return Some(tr.at(now));
        }
        if let Some(v) = self.state.borrow().get(&key) {
            return Some(v.clone());
        }
        match t {
            Tgt::Obj(_) => {
                let o = self.target_js(it, t);
                let v = it.get(&o, prop).ok()?;
                let v = if v.is_function() { it.call(&v, &o, &[]).ok()? } else { v };
                (!v.is_nullish()).then(|| js_to_json(&v))
            }
            Tgt::Node(n) => {
                let raw = {
                    let dom = self.host.dom.borrow();
                    if prop == "text" {
                        return Some(dom.text_content(n).into());
                    }
                    if let Some(a) = prop.strip_prefix("attr:") {
                        let s = dom.attr(n, a)?;
                        return Some(s.trim().parse::<f64>().map_or_else(|_| s.into(), num));
                    }
                    (self.host.env.computed)(&dom, n, prop)
                }?;
                match self.value(t, prop, &raw.as_str().into()) {
                    Val::Abs(J::String(s)) if matches!(s.as_str(), "" | "auto" | "normal") => None,
                    // Percentages of `x`/`y` belong to `xPercent`/`yPercent`, so numeric tracks never see text.
                    Val::Abs(v) => Some(v),
                    _ => None,
                }
            }
        }
    }

    fn current_or(&self, it: &mut Interp, t: Tgt, prop: &str, like: Option<&J>) -> J {
        let cur = self.current(it, t, prop);
        match (cur, like) {
            (Some(J::String(s)), Some(l)) if l.is_number() => {
                s.trim_end_matches("px").parse().map_or_else(|_| default_value(prop, like), num)
            }
            (Some(v), _) => v,
            (None, _) if matches!(prop, "width" | "height" | "left" | "top") => match t {
                Tgt::Node(n) => {
                    let r = (self.host.env.rect)(&self.host.dom.borrow(), n).unwrap_or_default();
                    num(match prop {
                        "width" => r.width,
                        "height" => r.height,
                        _ => 0.0,
                    })
                }
                Tgt::Obj(_) => num(0.0),
            },
            _ => default_value(prop, like),
        }
    }

    /// Parses an authored value into the canonical type of `prop`.
    fn value(&self, t: Tgt, prop: &str, v: &J) -> Val {
        let J::String(s) = v else {
            return Val::Abs(match v {
                J::Bool(b) if prop == "visible" => num(f64::from(u8::from(*b))),
                v => v.clone(),
            });
        };
        let s = s.trim();
        if let Some(args) = s.strip_prefix("random(").and_then(|r| r.strip_suffix(')')) {
            let list: Vec<&str> = args.trim_matches(['[', ']']).split(',').map(str::trim).collect();
            if args.starts_with('[') || list.iter().any(|a| a.parse::<f64>().is_err()) {
                let i = (self.random() * list.len() as f64) as usize;
                let pick = list.get(i).map_or("0", |p| p.trim_matches(['"', '\'']));
                return self.value(t, prop, &pick.into());
            }
            let n: Vec<f64> = list.iter().filter_map(|a| a.parse().ok()).collect();
            let (lo, hi) = (n.first().copied().unwrap_or(0.0), n.get(1).copied().unwrap_or(1.0));
            let r = lo + (hi - lo) * self.random();
            return Val::Abs(num(n.get(2).filter(|s| **s > 0.0).map_or(r, |s| (r / s).round() * s)));
        }
        if let Some((op, rest)) = s.split_once('=').filter(|(op, _)| matches!(*op, "+" | "-" | "*" | "/"))
            && let Val::Abs(J::Number(n)) = self.value(t, prop, &rest.into())
        {
            let n = n.as_f64().unwrap_or(0.0);
            return match op {
                "+" => Val::Add(n),
                "-" => Val::Add(-n),
                "*" => Val::Mul(n),
                _ => Val::Mul(if n == 0.0 { 1.0 } else { 1.0 / n }),
            };
        }
        if prop == "visible" {
            return Val::Abs(num(f64::from(u8::from(!matches!(s, "hidden" | "collapse" | "0")))));
        }
        if prop == "text" {
            return Val::Abs(s.into());
        }
        if is_color(prop) {
            return Val::Abs(parse_color(s).map_or_else(|| s.into(), |c| format_color(c).into()));
        }
        if matches!(prop, "filter" | "clipPath" | "boxShadow") {
            return Val::Abs(s.into());
        }
        let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
        let (Ok(n), unit) = (s.get(..split).unwrap_or("").trim().parse::<f64>(), s.get(split..).unwrap_or("")) else {
            return Val::Abs(s.into());
        };
        let (vw, vh) = self.host.env.viewport;
        let font = |n: usize| {
            let f = (self.host.env.computed)(&self.host.dom.borrow(), n, "fontSize");
            f.and_then(|f| f.trim_end_matches("px").parse::<f64>().ok()).unwrap_or(16.0)
        };
        let k = match (unit, t) {
            ("", _) | ("px", _) | ("deg", _) => 1.0,
            _ if matches!(t, Tgt::Obj(_)) || prop.starts_with("--") || prop.starts_with("attr:") => {
                return Val::Abs(s.into());
            }
            ("rad", _) => 180.0 / std::f64::consts::PI,
            ("turn", _) => 360.0,
            ("vw", _) => vw / 100.0,
            ("vh", _) => vh / 100.0,
            ("vmin", _) => vw.min(vh) / 100.0,
            ("vmax", _) => vw.max(vh) / 100.0,
            ("rem", _) => 16.0,
            ("em", Tgt::Node(n)) => font(n),
            ("%", Tgt::Node(n)) => {
                let dom = self.host.dom.borrow();
                let rect = |n: Option<NodeId>| {
                    n.and_then(|n| (self.host.env.rect)(&dom, n)).map_or((vw, vh), |r| (r.width, r.height))
                };
                match prop {
                    "width" | "left" | "right" => rect(dom.parent(n)).0 / 100.0,
                    "height" | "top" | "bottom" => rect(dom.parent(n)).1 / 100.0,
                    "borderRadius" => rect(Some(n)).0 / 100.0,
                    "x" => rect(Some(n)).0 / 100.0,
                    "y" => rect(Some(n)).1 / 100.0,
                    "opacity" | "scaleX" | "scaleY" => 0.01,
                    "xPercent" | "yPercent" => 1.0,
                    _ => return Val::Abs(s.into()),
                }
            }
            _ => return Val::Abs(s.into()),
        };
        if prop.starts_with("--") && !unit.is_empty() {
            return Val::Abs(s.into());
        }
        Val::Abs(num(n * k))
    }

    fn ease(&self, it: &mut Interp, v: &Value) -> Option<Rc<Ease>> {
        if v.is_function() {
            if let Ok(Value::Str(s)) = it.get(v, "@@ease") {
                return Ease::parse(&s).map(Rc::new);
            }
            let mut pts = Vec::with_capacity(61);
            for i in 0..=60 {
                let t = f64::from(i) / 60.0;
                pts.push((t, it.call(v, &Value::Undefined, &[Value::Num(t)]).ok()?.to_num()));
            }
            return pts.iter().all(|p| p.1.is_finite()).then(|| Rc::new(Ease::Points(pts)));
        }
        let Value::Str(s) = v else { return None };
        if let Ok(Value::Str(custom)) = it.get(&it.global("@@eases"), s) {
            return Ease::parse(&custom).map(Rc::new);
        }
        let e = Ease::parse(s);
        if e.is_none() {
            self.warn("unknown-ease", format!("unknown ease `{s}`; using power1.out"));
        }
        e.map(Rc::new)
    }

    fn warn(&self, code: &str, message: String) {
        self.host.diagnostics.borrow_mut().push(super::diagnostic(code, message));
    }

    /// Appends a declaration to the inline style attribute.
    fn style(&self, n: NodeId, prop: &str, value: &str) {
        let mut dom = self.host.dom.borrow_mut();
        let old = dom.attr(n, "style").unwrap_or("").trim().trim_end_matches(';').to_string();
        let sep = if old.is_empty() { "" } else { "; " };
        dom.set_attr(n, "style", &format!("{old}{sep}{prop}: {value}"));
        drop(dom);
        self.host.version.set(self.host.version.get() + 1);
    }

    fn path_len(&self, it: &mut Interp, n: NodeId) -> f64 {
        if let Some(d) = self.host.dom.borrow().attr(n, "d") {
            return crate::media::svg::path_length(d);
        }
        let el = it.host("element", n);
        let len = it.get(&el, "getTotalLength").and_then(|f| it.call(&f, &el, &[]));
        len.ok().and_then(|v| opt_num(&v)).unwrap_or(0.0)
    }

    /// Expands one `vars` object into canonical `(property, value)` pairs for target `i`.
    fn props(&self, it: &mut Interp, vars: &Value, t: Tgt, i: usize, all: &Value) -> R<Vec<(String, Val)>> {
        let mut out = Vec::new();
        let el = self.target_js(it, t);
        for k in it.keys(vars) {
            let mut v = it.get(vars, &k)?;
            if matches!(k.as_str(), "attr" | "css") && matches!(t, Tgt::Node(_)) && is_plain(&v) {
                for (p, x) in self.nested(it, &v, i, &el, all)? {
                    let names = if k == "css" { canonical_property(&p) } else { vec![format!("attr:{p}")] };
                    out.extend(names.into_iter().map(|n| (n.clone(), self.value(t, &n, &js_to_json(&x)))));
                }
                continue;
            }
            if v.is_function() && !RESERVED.contains(&k.as_str()) {
                v = it.call(&v, &el, &[Value::Num(i as f64), el.clone(), all.clone()])?;
            }
            let Tgt::Node(n) = t else {
                if !RESERVED.contains(&k.as_str()) && !v.is_nullish() {
                    out.push((k.clone(), self.value(t, &k, &js_to_json(&v))));
                }
                continue;
            };
            match k.as_str() {
                "transformOrigin" | "svgOrigin" => {
                    self.style(n, "transform-origin", &v.to_js_string());
                }
                "drawSVG" => {
                    let len = self.path_len(it, n);
                    let s = match &v {
                        Value::Bool(b) => if *b { "100%" } else { "0%" }.to_string(),
                        v => v.to_js_string(),
                    };
                    let one = |s: &str| match s.strip_suffix('%') {
                        Some(p) => p.parse::<f64>().unwrap_or(0.0) / 100.0 * len,
                        None => s.trim_end_matches("px").parse().unwrap_or(0.0),
                    };
                    let parts: Vec<f64> = s.split_whitespace().map(one).collect();
                    let (a, b) = match parts.as_slice() {
                        [b] => (0.0, *b),
                        [a, b, ..] => (*a, *b),
                        [] => (0.0, 0.0),
                    };
                    // A dash as long as the path exposes any prefix or suffix through the offset alone.
                    self.style(n, "stroke-dasharray", &format!("{len} {len}"));
                    out.push(("strokeDashoffset".into(), Val::Abs(num(if a > 0.0 { -a } else { len - b }))));
                    if a > 0.0 && b < len - EPS {
                        out.push(("strokeDasharray".into(), Val::Abs(format!("{} {len}", (b - a).max(0.0)).into())));
                    }
                }
                "text" | "scrambleText" | "textContent" | "innerText" | "innerHTML" => {
                    let v = if is_plain(&v) {
                        let inner = it.get(&v, "value")?;
                        if inner.is_nullish() { it.get(&v, "text")? } else { inner }
                    } else {
                        v
                    };
                    out.push(("text".into(), Val::Abs(js_to_json(&v))));
                }
                _ if RESERVED.contains(&k.as_str()) || v.is_nullish() => {}
                _ => {
                    let j = js_to_json(&v);
                    let pct = j.as_str().and_then(|s| s.trim().strip_suffix('%')).and_then(|p| p.parse::<f64>().ok());
                    for name in canonical_property(&k) {
                        if let (Some(p), "x" | "y") = (pct, name.as_str()) {
                            out.push((format!("{name}Percent"), Val::Abs(num(p))));
                        } else if name == "visible" && k == "autoAlpha" {
                            let on = j.as_f64().or_else(|| j.as_str()?.parse().ok()).is_none_or(|v| v > 0.0);
                            out.push((name, Val::Abs(num(f64::from(u8::from(on))))));
                        } else {
                            let val = self.value(t, &name, &j);
                            out.push((name, val));
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn nested(&self, it: &mut Interp, o: &Value, i: usize, el: &Value, all: &Value) -> R<Vec<(String, Value)>> {
        let mut out = Vec::new();
        for k in it.keys(o) {
            let mut v = it.get(o, &k)?;
            if v.is_function() {
                v = it.call(&v, el, &[Value::Num(i as f64), el.clone(), all.clone()])?;
            }
            out.push((k, v));
        }
        Ok(out)
    }

    fn merge(&self, it: &mut Interp, layers: &[Value]) -> R {
        let out = it.new_object();
        for l in layers.iter().filter(|l| matches!(l, Value::Obj(_))) {
            for k in it.keys(l) {
                let v = it.get(l, &k)?;
                it.set(&out, &k, v)?;
            }
        }
        Ok(out)
    }

    /// `gsap.utils.distribute` / stagger offsets for `n` items.
    fn distribute(&self, it: &mut Interp, cfg: &Value, items: &[Value]) -> R<Vec<f64>> {
        let n = items.len();
        if cfg.is_function() {
            let all = it.new_array(items.to_vec());
            let mut out = Vec::new();
            for (i, x) in items.iter().enumerate() {
                out.push(it.call(cfg, x, &[Value::Num(i as f64), x.clone(), all.clone()])?.to_num());
            }
            return Ok(out);
        }
        if let Some(each) = opt_num(cfg) {
            return Ok((0..n).map(|i| if each < 0.0 { (n - 1 - i) as f64 * -each } else { i as f64 * each }).collect());
        }
        if !matches!(cfg, Value::Obj(_)) {
            return Ok(vec![0.0; n]);
        }
        let from = it.get(cfg, "from")?;
        let grid = it.get(cfg, "grid")?;
        let axis = it.get(cfg, "axis")?.to_js_string();
        let base = opt_num(&it.get(cfg, "base")?).unwrap_or(0.0);
        let cols = match grid.as_array() {
            Some(g) => g.get(1).and_then(opt_num).unwrap_or(1.0).max(1.0) as usize,
            None if matches!(grid, Value::Str(_)) => {
                // `auto`: count the items sharing the first row.
                let dom = self.host.dom.borrow();
                let top = |v: &Value| v.as_host().and_then(|(_, n)| (self.host.env.rect)(&dom, n)).map(|r| r.y);
                let first = items.first().and_then(top);
                items.iter().take_while(|v| top(v) == first).count().max(1)
            }
            None => usize::MAX,
        };
        let wrap = cols.min(n.max(1));
        let (w, h) = ((wrap - 1) as f64, (n.div_ceil(wrap).max(1) - 1) as f64);
        let origin = match &from {
            Value::Num(i) => ((*i as usize % wrap) as f64, (*i as usize / wrap) as f64),
            Value::Str(s) if matches!(&**s, "center" | "edges") => (w / 2.0, h / 2.0),
            Value::Str(s) if &**s == "end" => (w, h),
            v => match v.as_array() {
                Some(r) => {
                    (w * r.first().and_then(opt_num).unwrap_or(0.0), h * r.get(1).and_then(opt_num).unwrap_or(0.0))
                }
                None => (0.0, 0.0),
            },
        };
        let mut dist: Vec<f64> = (0..n)
            .map(|i| {
                let (dx, dy) = ((i % wrap) as f64 - origin.0, (i / wrap) as f64 - origin.1);
                match axis.as_str() {
                    "x" => dx.abs(),
                    "y" => dy.abs(),
                    _ => dx.hypot(dy),
                }
            })
            .collect();
        if matches!(&from, Value::Str(s) if &**s == "random") {
            dist = (0..n).map(|i| i as f64).collect();
            for i in (1..n).rev() {
                dist.swap(i, (self.random() * (i + 1) as f64) as usize);
            }
        }
        let min = dist.iter().copied().fold(f64::INFINITY, f64::min);
        let max = dist.iter().copied().fold(0.0, f64::max) - min;
        let each = opt_num(&it.get(cfg, "each")?).unwrap_or(0.0);
        let rows = n as f64 / wrap as f64;
        let steps = match (cols > n, axis.as_str()) {
            (true, _) => n.saturating_sub(1) as f64,
            (_, "y") => rows,
            (_, "x") => wrap as f64,
            _ => rows.max(wrap as f64),
        };
        let mut amount = opt_num(&it.get(cfg, "amount")?).filter(|a| *a != 0.0).unwrap_or(each * steps);
        if matches!(&from, Value::Str(s) if &**s == "edges") {
            amount = -amount;
        }
        let base = if amount < 0.0 { base - amount } else { base };
        let e = it.get(cfg, "ease")?;
        let ease = self.ease(it, &e).unwrap_or_else(|| Rc::new(Ease::Linear));
        Ok(dist.iter().map(|d| base + amount * ease.eval(if max > 0.0 { (d - min) / max } else { 0.0 })).collect())
    }

    /// `snap` / `modifiers` of one property.
    fn post(&self, it: &mut Interp, vars: &Value, prop: &str, el: &Value) -> R<Option<PostFn>> {
        let snap = it.get(vars, "snap")?;
        let mods = it.get(vars, "modifiers")?;
        let round = it.get(vars, "roundProps")?;
        let find = |it: &mut Interp, o: &Value| -> R {
            if is_plain(o) {
                for k in it.keys(o) {
                    let text = matches!(k.as_str(), "textContent" | "innerText" | "innerHTML") && prop == "text";
                    if text || canonical_property(&k).iter().any(|c| c == prop) {
                        return it.get(o, &k);
                    }
                }
            }
            Ok(Value::Undefined)
        };
        let f = find(it, &mods)?;
        if f.is_function() {
            let el = el.clone();
            return Ok(Some(Rc::new(move |it, v| {
                let r = it.call(&f, &Value::Undefined, &[json_to_js(&v), el.clone()]);
                match r.as_ref().map(js_to_json) {
                    Ok(J::String(s)) => s.trim_end_matches("px").parse().map_or_else(|_| s.clone().into(), num),
                    Ok(r) if !r.is_null() => r,
                    _ => v,
                }
            })));
        }
        let mut s = find(it, &snap)?;
        let listed = |v: &Value| {
            v.to_js_string().split(',').any(|p| {
                canonical_property(p.trim()).iter().any(|c| c == prop) || (prop == "text" && p.trim() == "textContent")
            })
        };
        if listed(&round) || (matches!(snap, Value::Str(_)) && listed(&snap)) {
            s = Value::Num(1.0);
        }
        if s.is_nullish() {
            return Ok(None);
        }
        Ok(Some(Rc::new(move |it, v| match v.as_f64() {
            Some(n) => snap_to(it, &s, n).map_or(v, num),
            None => v,
        })))
    }

    /// Creates a tween. `from`/`to` are `None` when that end is the rendered value.
    fn tween(
        &self,
        it: &mut Interp,
        targets: &Value,
        from: Option<&Value>,
        to: Option<&Value>,
        tl: Option<usize>,
        set: bool,
    ) -> R<(usize, Value)> {
        let mut layers = vec![self.defaults.borrow().clone()];
        let mut chain = Vec::new();
        let mut p = tl;
        while let Some(id) = p {
            let v = self.with(id, |a| a.vars.clone());
            chain.push(if v.is_nullish() { v } else { it.get(&v, "defaults")? });
            p = self.with(id, |a| a.parent);
        }
        layers.extend(chain.into_iter().rev());
        layers.extend(to.or(from).cloned());
        let own = to.or(from).cloned().unwrap_or_default();
        let vars = self.merge(it, &layers)?;
        let n = |it: &mut Interp, k: &str| -> R<Option<f64>> { Ok(opt_num(&it.get(&vars, k)?)) };
        let tgts = self.target(it, targets);
        let mut items = Vec::new();
        for t in &tgts {
            items.push(self.target_js(it, *t));
        }
        if tgts.is_empty() && matches!(targets, Value::Str(_)) {
            self.warn("gsap-target-not-found", format!("GSAP target {} not found", targets.to_js_string()));
        }
        let all = it.new_array(items.clone());
        let first = items.first().cloned().unwrap_or_default();
        let per = |it: &mut Interp, k: &str, i: usize, el: &Value| -> R<Option<f64>> {
            let v = it.get(&vars, k)?;
            let v =
                if v.is_function() { it.call(&v, el, &[Value::Num(i as f64), el.clone(), all.clone()])? } else { v };
            Ok(opt_num(&v))
        };
        let ev = it.get(&vars, "ease")?;
        let default_ease = || Rc::new(Ease::PowOut(2.0));
        let ease = self.ease(it, &ev).unwrap_or_else(default_ease);
        let kf = it.get(&vars, "keyframes")?;
        let stagger = it.get(&vars, "stagger")?;
        let mut offsets = self.distribute(it, &stagger, &items)?;
        let shift = offsets.iter().copied().filter(|o| o.is_finite()).fold(f64::INFINITY, f64::min).min(0.0);
        offsets.iter_mut().for_each(|o| *o = if o.is_finite() { *o - shift } else { 0.0 });
        let mut delay = n(it, "delay")?.unwrap_or(0.0);
        let mut dur = 0.0f64;
        let mut pieces: Vec<Piece> = Vec::new();
        let start_at = it.get(&vars, "startAt")?;
        let from = from.cloned().or_else(|| is_plain(&start_at).then_some(start_at));
        let sub_repeat = if is_plain(&stagger) { opt_num(&it.get(&stagger, "repeat")?).unwrap_or(0.0) } else { 0.0 };
        let varying = it.get(&vars, "delay")?.is_function();
        for (i, t) in tgts.iter().enumerate() {
            let el = items.get(i).cloned().unwrap_or_default();
            let mut off = offsets.get(i).copied().unwrap_or(0.0);
            if varying {
                off += per(it, "delay", i, &el)?.unwrap_or(0.0);
                delay = 0.0;
            }
            let d = if set { 0.0 } else { per(it, "duration", i, &el)?.unwrap_or(0.5).max(0.0) };
            let slot = Slot { t: *t, i, all: &all, off, d };
            let lo = pieces.len();
            let mut d_used = d;
            if matches!(kf, Value::Obj(_)) {
                d_used = self.keyframes(it, &kf, &vars, &slot, &mut pieces)?;
            }
            {
                let ends = match (&from, to) {
                    (Some(f), None) => (Some(f.clone()), None),
                    (f, t) => (f.clone(), t.cloned()),
                };
                let mut fv = match &ends.0 {
                    Some(f) => self.props(it, f, *t, i, &all)?,
                    None => Vec::new(),
                };
                let tv = match &ends.1 {
                    Some(v) => self.props(it, v, *t, i, &all)?,
                    None => Vec::new(),
                };
                let mut push = |prop: String, from: Option<Val>, to: Option<Val>| {
                    let ease = ease.clone();
                    pieces.push(Piece {
                        tgt: *t,
                        prop,
                        u0: off,
                        u1: off + d,
                        from,
                        to,
                        ease,
                        rev: false,
                        same_as: None,
                        post: None,
                    });
                };
                for (p, v) in tv {
                    let f = fv.iter().position(|x| x.0 == p).map(|i| fv.remove(i).1);
                    push(p, f, Some(v));
                }
                for (p, v) in fv {
                    push(p, Some(v), None);
                }
            }
            let path = it.get(&vars, "motionPath")?;
            if !path.is_nullish() {
                self.motion_path(it, &path, &slot, &ease, &mut pieces)?;
            }
            for p in pieces.iter_mut().skip(lo) {
                p.post = self.post(it, &vars, &p.prop, &el)?;
            }
            let mut end = off + d_used;
            if sub_repeat != 0.0 && d_used > 0.0 {
                let rd = opt_num(&it.get(&stagger, "repeatDelay")?).unwrap_or(0.0).max(0.0);
                let yoyo = it.get(&stagger, "yoyo")?.truthy();
                let reps = if sub_repeat < 0.0 {
                    ((self.limit() - off) / (d_used + rd)).ceil().max(1.0) - 1.0
                } else {
                    sub_repeat
                };
                let hi = pieces.len();
                for r in 1..=(reps.min(2000.0) as usize) {
                    let base = r as f64 * (d_used + rd);
                    let rev = yoyo && r % 2 == 1;
                    for j in lo..hi {
                        let Some(mut p) = pieces.get(j).cloned() else { break };
                        let (a, b) = (p.u0 - off, p.u1 - off);
                        (p.u0, p.u1) = if rev { (d_used - b, d_used - a) } else { (a, b) };
                        p.u0 += off + base;
                        p.u1 += off + base;
                        p.rev = rev;
                        p.same_as = Some(j);
                        pieces.push(p);
                    }
                }
                end = off + reps * (d_used + rd) + d_used;
            }
            dur = dur.max(end);
        }
        if tgts.is_empty() && !set {
            dur = per(it, "duration", 0, &first)?.unwrap_or(0.5).max(0.0);
        }
        // `from` ends are captured now; `from` values render immediately unless told otherwise.
        let imm = it.get(&vars, "immediateRender")?;
        let immediate = if imm.is_nullish() { (set && tl.is_none()) || from.is_some() } else { imm.truthy() };
        for p in pieces.iter_mut().filter(|p| p.same_as.is_none()) {
            if p.to.is_none() {
                let like = match &p.from {
                    Some(Val::Abs(v)) => Some(v.clone()),
                    _ => None,
                };
                let cur = self.current_or(it, p.tgt, &p.prop, like.as_ref());
                p.to = Some(Val::Abs(cur));
            }
            let shown = if set { &p.to } else { &p.from };
            if immediate && let Some(v) = shown.clone() {
                let v = self.resolve(it, p.tgt, &p.prop, &v);
                if set {
                    p.to = Some(Val::Abs(v.clone()));
                } else {
                    p.from = Some(Val::Abs(v.clone()));
                }
                self.render(it, p.tgt, &p.prop, v);
            }
        }
        let mut a = Anim { dur, delay, scale: 1.0, pieces, targets: items, vars: vars.clone(), ..Anim::default() };
        a.targets = if a.targets.is_empty() { targets.as_array().unwrap_or_default() } else { a.targets };
        a.start = delay;
        self.finish(it, a, &own)
    }

    /// Reads the options shared by tweens and timelines and registers the animation.
    fn finish(&self, it: &mut Interp, mut a: Anim, own: &Value) -> R<(usize, Value)> {
        let vars = a.vars.clone();
        if matches!(vars, Value::Obj(_)) {
            a.repeat = opt_num(&it.get(&vars, "repeat")?).unwrap_or(0.0);
            a.repeat_delay = opt_num(&it.get(&vars, "repeatDelay")?).unwrap_or(0.0).max(0.0);
            a.yoyo = it.get(&vars, "yoyo")?.truthy();
            a.scale = opt_num(&it.get(&vars, "timeScale")?).filter(|s| *s > 0.0).unwrap_or(1.0);
            a.paused = it.get(&vars, "paused")?.truthy();
            let y = it.get(&vars, "yoyoEase")?;
            a.yoyo |= y.truthy();
            a.yoyo_ease = self.ease(it, &y);
            for cb in CALLBACKS {
                let f = it.get(own, cb)?;
                if f.is_function() {
                    let args = it.get(own, &format!("{cb}Params"))?.as_array().unwrap_or_default();
                    a.callbacks.push(((*cb).to_string(), f, args));
                }
            }
        }
        Ok(self.new_anim(a))
    }

    fn resolve(&self, it: &mut Interp, t: Tgt, prop: &str, v: &Val) -> J {
        let base = match v {
            Val::Abs(v) => return v.clone(),
            _ => self.current_or(it, t, prop, Some(&num(0.0))).as_f64().unwrap_or(0.0),
        };
        num(match v {
            Val::Add(d) => base + d,
            Val::Mul(k) => base * k,
            Val::Abs(_) => base,
        })
    }

    /// Makes `v` the value rendered now.
    fn render(&self, it: &mut Interp, t: Tgt, prop: &str, v: J) {
        if let (Some(w), Tgt::Node(node)) = (self.host.writes.borrow_mut().as_mut(), t) {
            w.push(DomWrite { node, property: prop.into(), value: v });
            return;
        }
        if matches!(t, Tgt::Obj(_)) {
            let o = self.target_js(it, t);
            let _ = it.set(&o, prop, json_to_js(&v));
            if self.now.get().is_some() {
                return;
            }
        }
        self.state.borrow_mut().insert((t, prop.into()), v);
    }

    /// Appends the pieces of a `keyframes` value and returns the iteration length.
    fn keyframes(&self, it: &mut Interp, kf: &Value, vars: &Value, slot: &Slot<'_>, out: &mut Vec<Piece>) -> R<f64> {
        let Slot { t, i, all, off, d } = *slot;
        let piece = |prop, u0, u1, from, to, ease: &Rc<Ease>| Piece {
            tgt: t,
            prop,
            u0,
            u1,
            from,
            to,
            ease: ease.clone(),
            rev: false,
            same_as: None,
            post: None,
        };
        if let Some(frames) = kf.as_array() {
            let own = it.get(vars, "duration")?;
            let share = (!own.is_nullish()).then(|| d / frames.len().max(1) as f64);
            let mut at = 0.0f64;
            for f in frames {
                let e = it.get(&f, "ease")?;
                let ease = self.ease(it, &e).unwrap_or_else(|| Rc::new(Ease::PowOut(2.0)));
                let fd = opt_num(&it.get(&f, "duration")?).or(share).unwrap_or(0.5).max(0.0);
                at = (at + opt_num(&it.get(&f, "delay")?).unwrap_or(0.0)).max(0.0);
                for (p, v) in self.props(it, &f, t, i, all)? {
                    out.push(piece(p, off + at, off + at + fd, None, Some(v), &ease));
                }
                at += fd;
            }
            return Ok(at);
        }
        let ev = it.get(kf, "easeEach")?;
        let ev = if ev.is_nullish() { it.get(kf, "ease")? } else { ev };
        let each = self.ease(it, &ev);
        let mut stops: Vec<(f64, Value, Option<Rc<Ease>>)> = Vec::new();
        for k in it.keys(kf) {
            if matches!(k.as_str(), "ease" | "easeEach") {
                continue;
            }
            let v = it.get(kf, &k)?;
            if let Some(p) = k.trim().strip_suffix('%').and_then(|p| p.trim().parse::<f64>().ok()) {
                let e = it.get(&v, "ease")?;
                let e = self.ease(it, &e);
                stops.push(((p / 100.0).clamp(0.0, 1.0), v, e));
            } else if let Some(list) = v.as_array() {
                let n = list.len().saturating_sub(1).max(1) as f64;
                for (j, x) in list.into_iter().enumerate() {
                    let o = it.new_object();
                    it.set(&o, &k, x)?;
                    stops.push((j as f64 / n, o, None));
                }
            }
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let each = each.unwrap_or_else(|| Rc::new(Ease::PowInOut(2.0)));
        let mut last: BTreeMap<String, f64> = BTreeMap::new();
        for (p, v, e) in stops {
            let ease = e.unwrap_or_else(|| each.clone());
            for (prop, v) in self.props(it, &v, t, i, all)? {
                let u0 = last.insert(prop.clone(), p).unwrap_or(0.0);
                out.push(piece(prop, off + u0 * d, off + p * d, None, Some(v), &ease));
            }
        }
        Ok(d)
    }

    fn motion_path(&self, it: &mut Interp, cfg: &Value, slot: &Slot<'_>, ease: &Ease, out: &mut Vec<Piece>) -> R<()> {
        let Slot { t, off, d, .. } = *slot;
        let plain = is_plain(cfg);
        let path = if plain { it.get(cfg, "path")? } else { cfg.clone() };
        let get = |it: &mut Interp, k: &str| if plain { it.get(cfg, k) } else { Ok(Value::Undefined) };
        let mut pts: Vec<[f64; 2]> = Vec::new();
        if let Some(list) = path.as_array() {
            let mut nodes = Vec::new();
            for p in &list {
                let (x, y) = (it.get(p, "x")?, it.get(p, "y")?);
                nodes.push([opt_num(&x).unwrap_or(0.0), opt_num(&y).unwrap_or(0.0)]);
            }
            // Relative to where the element is, as GSAP prepends the current position.
            let cur = |it: &mut Interp, p: &str| self.current_or(it, t, p, Some(&num(0.0))).as_f64().unwrap_or(0.0);
            nodes.insert(0, [cur(it, "x"), cur(it, "y")]);
            let at = |i: usize| nodes.get(i.min(nodes.len() - 1)).copied().unwrap_or_default();
            for i in 0..nodes.len() - 1 {
                let (a, b, c, e) = (at(i.saturating_sub(1)), at(i), at(i + 1), at(i + 2));
                let c1: [f64; 2] = std::array::from_fn(|k| b[k] + (c[k] - a[k]) / 6.0);
                let c2: [f64; 2] = std::array::from_fn(|k| c[k] - (e[k] - b[k]) / 6.0);
                flatten_cubic(b, c1, c2, c, &mut pts);
            }
        } else {
            let mut data = path.to_js_string();
            if !data.trim_start().starts_with(['M', 'm']) {
                let n = resolve_nodes(it, &self.host, &path, None).first().copied();
                data = n.and_then(|n| self.host.dom.borrow().attr(n, "d").map(str::to_string)).unwrap_or_default();
            }
            for b in crate::media::svg::path_to_beziers(&data).unwrap_or_default() {
                let next = b.vertices.iter().skip(1).chain(b.vertices.first().filter(|_| b.closed));
                for (a, c) in b.vertices.iter().zip(next) {
                    let add = |p: [f64; 2], q: [f64; 2]| [p[0] + q[0], p[1] + q[1]];
                    flatten_cubic(a.pos, add(a.pos, a.out_tangent), add(c.pos, c.in_tangent), c.pos, &mut pts);
                }
            }
        }
        if pts.len() < 2 {
            return Ok(());
        }
        let align = get(it, "align")?;
        if align.truthy()
            && let Tgt::Node(n) = t
        {
            let dom = self.host.dom.borrow();
            let r = (self.host.env.rect)(&dom, n).unwrap_or_default();
            let base = resolve_nodes(it, &self.host, &align, None)
                .first()
                .map_or([0.0, 0.0], |a| (self.host.env.rect)(&dom, *a).map_or([0.0, 0.0], |r| [r.x, r.y]));
            let o = it.get(cfg, "alignOrigin")?.as_array().unwrap_or_default();
            let o = |i: usize| o.get(i).and_then(opt_num).unwrap_or(0.0);
            let (dx, dy) = (base[0] - r.x - r.width * o(0), base[1] - r.y - r.height * o(1));
            pts.iter_mut().for_each(|p| *p = [p[0] + dx, p[1] + dy]);
        }
        let mut lens = vec![0.0];
        let mut total = 0.0;
        for w in pts.windows(2) {
            if let [a, b] = w {
                total += (b[0] - a[0]).hypot(b[1] - a[1]);
                lens.push(total);
            }
        }
        let start = opt_num(&get(it, "start")?).unwrap_or(0.0);
        let end = opt_num(&get(it, "end")?).unwrap_or(1.0);
        let auto = get(it, "autoRotate")?;
        let spin = auto.truthy().then(|| opt_num(&auto).unwrap_or(0.0));
        let at = |p: f64| {
            let l = (start + (end - start) * p).clamp(0.0, 1.0) * total;
            let i = lens.partition_point(|x| *x < l).clamp(1, pts.len() - 1);
            let (a, b) = (pts.get(i - 1).copied().unwrap_or_default(), pts.get(i).copied().unwrap_or_default());
            let (la, lb) = (lens.get(i - 1).copied().unwrap_or(0.0), lens.get(i).copied().unwrap_or(0.0));
            let k = if lb > la { (l - la) / (lb - la) } else { 0.0 };
            let ang = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
            [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, ang]
        };
        let n = ((d * 30.0).ceil() as usize).clamp(1, 240);
        let linear = Rc::new(Ease::Linear);
        let mut prev = at(ease.eval(0.0));
        for i in 1..=n {
            let mut q = at(ease.eval(i as f64 / n as f64));
            q[2] = prev[2] + (q[2] - prev[2] + 180.0).rem_euclid(360.0) - 180.0;
            let u = |i: usize| off + d * i as f64 / n as f64;
            let mut add = |prop: &str, a: f64, b: f64| {
                out.push(Piece {
                    tgt: t,
                    prop: prop.into(),
                    u0: u(i - 1),
                    u1: u(i),
                    from: Some(Val::Abs(num(a))),
                    to: Some(Val::Abs(num(b))),
                    ease: linear.clone(),
                    rev: false,
                    same_as: None,
                    post: None,
                });
            };
            add("x", prev[0], q[0]);
            add("y", prev[1], q[1]);
            if let Some(extra) = spin {
                add("rotation", prev[2] + extra, q[2] + extra);
            }
            prev = q;
        }
        Ok(())
    }

    /// Emits instances of `id`'s pieces; global time = `b + a * local`, local being the animation's own total time.
    fn flatten(&self, id: usize, a: f64, b: f64, out: &mut Lowering) {
        let dur = self.duration(id);
        let (n, rep, rd, yoyo, yoyo_ease) =
            self.with(id, |x| (x.pieces.len(), x.repeat, x.repeat_delay, x.yoyo, x.yoyo_ease.clone()));
        let children = self.with(id, |x| x.children.clone());
        if self.with(id, |x| x.killed) {
            return;
        }
        let reps = if rep < 0.0 { f64::INFINITY } else { rep };
        let step = dur + rd;
        let mut k = 0.0;
        while k <= reps {
            if k > 0.0 && (step <= EPS || (rep < 0.0 && b + a * k * step >= self.limit() - EPS) || k > 5000.0) {
                break;
            }
            let rev = yoyo && k % 2.0 == 1.0;
            let (ia, ib) = if rev { (-a, b + a * (k * step + dur)) } else { (a, b + a * k * step) };
            let ends = (ib.min(ib + ia * dur), ib.max(ib + ia * dur));
            out.runs.push(Run {
                anim: id,
                t0: ends.0,
                t1: ends.1,
                rev: ia < 0.0,
                first: k == 0.0,
                last: k + 1.0 > reps,
            });
            for i in 0..n {
                let Some((u0, u1, r)) = self.with(id, |x| x.pieces.get(i).map(|p| (p.u0, p.u1, p.rev))) else { break };
                if out.insts.len() >= MAX_INSTANCES {
                    return;
                }
                let (x, y) = (ib + ia * u0, ib + ia * u1);
                let ease = yoyo_ease.clone().filter(|_| rev);
                out.insts.push(Inst { anim: id, piece: i, t0: x.min(y), t1: x.max(y), rev: (ia < 0.0) ^ r, ease });
            }
            for c in &children {
                let (s, scale) = self.with(*c, |x| (x.start, x.scale));
                let ca = ia / if scale > 0.0 { scale } else { 1.0 };
                if self.with(*c, |x| x.reversed) {
                    self.flatten(*c, -ca, ib + ia * s + ca * self.total(*c), out);
                } else {
                    self.flatten(*c, ca, ib + ia * s, out);
                }
            }
            k += 1.0;
        }
    }

    fn resolve_segments(&self, it: &mut Interp, insts: &[Inst]) {
        let mut ends: HashMap<(usize, usize), (J, J)> = HashMap::new();
        for x in insts {
            let Some(p) = self.with(x.anim, |a| a.pieces.get(x.piece).cloned()) else { continue };
            if p.prop.is_empty() {
                continue;
            }
            let key = (p.tgt, p.prop.clone());
            if !self.tracks.borrow().contains_key(&key) {
                let like = p.to.iter().chain(&p.from).next().map(|v| match v {
                    Val::Abs(v) => v.clone(),
                    _ => num(0.0),
                });
                let base = self.current_or(it, p.tgt, &p.prop, like.as_ref());
                self.tracks.borrow_mut().insert(key.clone(), Track { base, segs: Vec::new() });
            }
            let now = self.tracks.borrow().get(&key).map(|t| t.at(x.t0)).unwrap_or_default();
            let slot = (x.anim, p.same_as.unwrap_or(x.piece));
            let (v0, v1) = ends
                .entry(slot)
                .or_insert_with(|| {
                    let fix = |v: &Val, base: &J| match v {
                        Val::Abs(v) => v.clone(),
                        Val::Add(d) => num(base.as_f64().unwrap_or(0.0) + d),
                        Val::Mul(k) => num(base.as_f64().unwrap_or(0.0) * k),
                    };
                    let v0 = p.from.as_ref().map_or_else(|| now.clone(), |v| fix(v, &now));
                    let v1 = p.to.as_ref().map_or_else(|| now.clone(), |v| fix(v, &v0));
                    (v0, v1)
                })
                .clone();
            let ease = match &x.ease {
                Some(e) => e.clone(),
                None if x.rev => Rc::new(p.ease.reversed()),
                None => p.ease.clone(),
            };
            let (v0, v1) = if x.rev { (v1, v0) } else { (v0, v1) };
            let seg = Seg { t0: x.t0, t1: x.t1, v0, v1, ease };
            let segs = self.discretise(it, &p, seg);
            if let Some(tr) = self.tracks.borrow_mut().get_mut(&key) {
                segs.into_iter().for_each(|s| tr.push(s));
            }
        }
    }

    /// Splits segments whose values are not a plain interpolation (text, snapping, visibility).
    fn discretise(&self, it: &mut Interp, p: &Piece, seg: Seg) -> Vec<Seg> {
        let hold = Rc::new(Ease::Hold);
        let jump = |t: f64, from: &J, v: J| Seg { t0: t, t1: t, v0: from.clone(), v1: v, ease: hold.clone() };
        if seg.t1 - seg.t0 < EPS {
            let v = match &p.post {
                Some(f) => f(it, seg.v1.clone()),
                None => seg.v1.clone(),
            };
            return vec![jump(seg.t0, &v, v.clone())];
        }
        if p.prop == "visible" {
            // Visible throughout whenever either end is.
            let on = if [&seg.v0, &seg.v1].iter().any(|v| v.as_f64().is_some_and(|v| v > 0.0)) {
                num(1.0)
            } else {
                num(0.0)
            };
            return vec![jump(seg.t0, &on, on.clone()), jump(seg.t1, &seg.v1, seg.v1.clone())];
        }
        let numeric = |v: &J| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
        let text = p.prop == "text";
        if !text && p.post.is_none() {
            return vec![seg];
        }
        let fps = self.host.env.fps.clamp(1.0, 240.0);
        let n = ((seg.t1 - seg.t0) * fps).ceil().clamp(1.0, 20_000.0) as usize;
        let count = numeric(&seg.v1).map(|b| (numeric(&seg.v0).unwrap_or(0.0), b));
        let chars = |v: &J| v.as_str().map_or_else(|| v.to_string(), str::to_string).chars().collect::<Vec<char>>();
        let (old, new) = (chars(&seg.v0), chars(&seg.v1));
        let mut out: Vec<Seg> = Vec::new();
        for i in 0..=n {
            let u = i as f64 / n as f64;
            let e = seg.ease.eval(u);
            let raw = match count {
                Some((a, b)) if text => num(a + (b - a) * e),
                _ if text => {
                    let shown = (new.len() as f64 * e.clamp(0.0, 1.0)).round() as usize;
                    let keep = (old.len() as f64 * e.clamp(0.0, 1.0)).round() as usize;
                    new.iter().take(shown).chain(old.iter().skip(keep)).collect::<String>().into()
                }
                _ => seg.at(seg.t0 + (seg.t1 - seg.t0) * u),
            };
            let mut v = match &p.post {
                Some(f) => f(it, raw),
                None => raw,
            };
            if text && let Some(x) = v.as_f64() {
                v = crate::js::value::num_to_string(x).into();
            }
            if out.last().is_none_or(|s| !same(&s.v1, &v)) {
                out.push(jump(seg.t0 + (seg.t1 - seg.t0) * u, &v, v.clone()));
            }
        }
        out
    }
}

fn flatten_cubic(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2], out: &mut Vec<[f64; 2]>) {
    for i in usize::from(!out.is_empty())..=24 {
        let t = i as f64 / 24.0;
        let s = 1.0 - t;
        out.push(std::array::from_fn(|k| {
            s * s * s * a[k] + 3.0 * s * s * t * b[k] + 3.0 * s * t * t * c[k] + t * t * t * d[k]
        }));
    }
}

/// `snap` semantics: increment, array of values, or `{increment|values, radius}`.
fn snap_to(it: &mut Interp, cfg: &Value, n: f64) -> Option<f64> {
    if let Some(step) = opt_num(cfg) {
        return Some(if step == 0.0 { n } else { (n / step).round() * step });
    }
    if cfg.is_function() {
        return opt_num(&it.call(cfg, &Value::Undefined, &[Value::Num(n)]).ok()?);
    }
    if let Some(list) = cfg.as_array() {
        return list.iter().filter_map(opt_num).min_by(|a, b| (a - n).abs().total_cmp(&(b - n).abs()));
    }
    let inner = ["increment", "values"].iter().find_map(|k| it.get(cfg, k).ok().filter(|v| !v.is_nullish()))?;
    let s = snap_to(it, &inner, n)?;
    let radius = opt_num(&it.get(cfg, "radius").ok()?).unwrap_or(f64::INFINITY);
    Some(if (s - n).abs() <= radius { s } else { n })
}

/// Target `i` of a tween with its stagger offset and duration.
struct Slot<'a> {
    t: Tgt,
    i: usize,
    all: &'a Value,
    off: f64,
    d: f64,
}

struct Inst {
    anim: usize,
    piece: usize,
    t0: f64,
    t1: f64,
    rev: bool,
    ease: Option<Rc<Ease>>,
}

/// One iteration of an animation in absolute time, for callbacks and playheads.
struct Run {
    anim: usize,
    t0: f64,
    t1: f64,
    rev: bool,
    first: bool,
    last: bool,
}

#[derive(Default)]
struct Lowering {
    insts: Vec<Inst>,
    runs: Vec<Run>,
}

fn id_of(v: &Value) -> Option<usize> {
    let Value::Obj(o) = v else { return None };
    o.borrow().own("@@anim").map(|n| n.to_num() as usize)
}

/// Lowers everything registered on `window.__timelines` (or, failing that, every root animation).
pub(super) fn lower(rt: &Rc<Runtime>, it: &mut Interp) -> (TrackMap, Vec<(String, f64)>) {
    let env = &rt.host.env;
    let mut timelines = Vec::new();
    let mut low = Lowering::default();
    let mut adapters = Vec::new();
    let reg = it.global("__timelines");
    for k in it.keys(&reg) {
        let Ok(v) = it.get(&reg, &k) else { continue };
        let off = (env.timeline_offset)(&k);
        if let Some(id) = id_of(&v) {
            rt.flatten(id, 1.0 / rt.with(id, |a| a.scale).max(EPS), off, &mut low);
            timelines.push((k, rt.total(id)));
            continue;
        }
        for m in ["renderFrame", "seek", "time", "totalTime"] {
            let Ok(f) = it.get(&v, m) else { continue };
            if f.is_function() {
                let d = it.get(&v, "duration").ok();
                let d = d.and_then(|d| if d.is_function() { it.call(&d, &v, &[]).ok() } else { Some(d) });
                let d = d.as_ref().and_then(opt_num).unwrap_or(rt.limit());
                adapters.push((f, v.clone(), off, d));
                timelines.push((k, d));
                break;
            }
        }
    }
    if !timelines.is_empty() {
        let lowered: BTreeSet<usize> = low.runs.iter().map(|r| r.anim).collect();
        let anims = rt.anims.borrow();
        let stray = |(i, a): &(usize, &Anim)| {
            a.parent.is_none() && !a.killed && !lowered.contains(i) && (a.dur > 0.0 || !a.children.is_empty())
        };
        let n = anims.iter().enumerate().filter(stray).count();
        if n > 0 {
            rt.warn("gsap-unregistered", format!("{n} animation(s) outside window.__timelines are not rendered"));
        }
    }
    if timelines.is_empty() {
        let n = rt.anims.borrow().len();
        for id in 0..n {
            if rt.with(id, |a| a.parent.is_none()) {
                let (s, scale) = rt.with(id, |a| (a.start, a.scale));
                rt.flatten(id, 1.0 / scale.max(EPS), s, &mut low);
            }
        }
    }
    low.insts.sort_by(|a, b| a.t0.total_cmp(&b.t0));
    rt.resolve_segments(it, &low.insts);
    {
        let state = rt.state.borrow();
        let mut tracks = rt.tracks.borrow_mut();
        for (k, v) in state.iter() {
            tracks.entry(k.clone()).or_insert_with(|| Track { base: v.clone(), segs: Vec::new() });
        }
    }
    let mut out = TrackMap::new();
    for ((t, p), tr) in rt.tracks.borrow().iter() {
        if let Tgt::Node(n) = t {
            out.insert((*n, p.clone()), tr.keys(p));
        }
    }
    sample(rt, it, &low.runs, &adapters, &mut out);
    (out, timelines)
}

/// Replays callbacks and custom seekable adapters frame by frame, turning their DOM writes into tracks.
fn sample(rt: &Rc<Runtime>, it: &mut Interp, runs: &[Run], adapters: &[(Value, Value, f64, f64)], out: &mut TrackMap) {
    let fps = rt.host.env.fps.clamp(1.0, 240.0);
    let live: Vec<&Run> = runs.iter().filter(|r| rt.with(r.anim, |a| !a.callbacks.is_empty())).collect();
    let mut times = BTreeSet::new();
    let tick = |t: f64| (t * 1e6).round() as i64;
    for (a, b) in live.iter().map(|r| (r.t0, r.t1)).chain(adapters.iter().map(|a| (a.2, a.2 + a.3))) {
        let b = b.min(a + 3600.0);
        times.extend([tick(a), tick(b)]);
        times.extend(((a * fps).ceil() as i64..=(b * fps).floor() as i64).map(|f| tick(f as f64 / fps)));
    }
    let mut logs: BTreeMap<(NodeId, String), Vec<(f64, J)>> = BTreeMap::new();
    let mut failed = false;
    for t in times.into_iter().map(|t| t as f64 / 1e6) {
        rt.now.set(Some(t));
        let proxies: Vec<(Tgt, String, J)> = {
            let tracks = rt.tracks.borrow();
            let objs = tracks.iter().filter(|((k, _), _)| matches!(k, Tgt::Obj(_)));
            objs.map(|((k, p), tr)| (*k, p.clone(), tr.at(t))).collect()
        };
        for (k, p, v) in proxies {
            let o = rt.target_js(it, k);
            let _ = it.set(&o, &p, json_to_js(&v));
        }
        *rt.host.writes.borrow_mut() = Some(Vec::new());
        for r in runs.iter().filter(|r| t >= r.t0 - EPS && t <= r.t1 + EPS) {
            let c = if r.rev { r.t1 - t } else { t - r.t0 };
            rt.with(r.anim, |a| a.cursor = c.max(0.0));
        }
        let mut errors = Vec::new();
        for r in live.iter().filter(|r| t >= r.t0 - 1e-6 && t <= r.t1 + 1e-6) {
            let (cbs, this) = rt.with(r.anim, |a| (a.callbacks.clone(), a.js.clone()));
            let (at0, at1) = (tick(r.t0) == tick(t), tick(r.t1) == tick(t));
            for (name, f, args) in cbs {
                let fire = match name.as_str() {
                    "onStart" => at0 && r.first,
                    "onRepeat" => at0 && !r.first,
                    "onComplete" => at1 && r.last,
                    _ => true,
                };
                if fire && let Err(e) = it.call(&f, &this, &args) {
                    errors.push(e);
                }
            }
        }
        for (f, this, off, d) in adapters {
            if t >= off - EPS
                && t <= off + d + EPS
                && let Err(e) = it.call(f, this, &[Value::Num(t - off)])
            {
                errors.push(e);
            }
        }
        if let Some(e) = errors.first().filter(|_| !failed) {
            failed = true;
            rt.warn("script-error", format!("animation callback failed: {}", e.message));
        }
        for w in rt.host.writes.borrow_mut().take().unwrap_or_default() {
            let log = logs.entry((w.node, w.property)).or_default();
            log.retain(|l| l.0 < t);
            log.push((t, w.value));
        }
        if it.steps == 0 {
            break;
        }
    }
    rt.now.set(None);
    for ((node, prop), log) in logs {
        let Some(first) = log.first() else { continue };
        let mut tr = Track { base: first.1.clone(), segs: Vec::new() };
        if first.0 > EPS
            && let Some(v) = rt.current(it, Tgt::Node(node), &prop)
        {
            tr.base = v;
        }
        let linear = Rc::new(Ease::Linear);
        let mut prev: Option<(f64, J)> = None;
        let mut keys = Vec::new();
        for (t, v) in log {
            let smooth = v.is_number() && prop != "visible";
            let lerp = prev.as_ref().filter(|p| smooth && t - p.0 < 1.5 / fps && p.1.is_number());
            match lerp {
                Some(p) => keys.push(Seg { t0: p.0, t1: t, v0: p.1.clone(), v1: v.clone(), ease: linear.clone() }),
                None if prev.as_ref().is_some_and(|p| same(&p.1, &v)) => {}
                None => keys.push(Seg { t0: t, t1: t, v0: v.clone(), v1: v.clone(), ease: linear.clone() }),
            }
            prev = Some((t, v));
        }
        for s in keys {
            // Collinear neighbours collapse into one segment.
            if let Some(l) = tr.segs.last_mut()
                && l.t1 > l.t0
                && s.t1 > s.t0
                && let (Some(a), Some(b), Some(c)) = (l.v0.as_f64(), l.v1.as_f64(), s.v1.as_f64())
                && (a + (c - a) * (l.t1 - l.t0) / (s.t1 - l.t0) - b).abs() < 1e-6 * (1.0 + b.abs())
            {
                (l.t1, l.v1) = (s.t1, s.v1);
                continue;
            }
            tr.segs.push(s);
        }
        out.insert((node, prop.clone()), tr.keys(&prop));
    }
}

fn method(
    it: &mut Interp,
    rt: &Rc<Runtime>,
    obj: &Value,
    names: &[&str],
    f: impl Fn(&Rc<Runtime>, &mut Interp, &Value, &[Value]) -> R + Clone + 'static,
) {
    for n in names {
        let (rt, f) = (rt.clone(), f.clone());
        let v = it.native(n, move |it, this, a| f(&rt, it, this, a));
        let _ = it.set(obj, n, v);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    To,
    From,
    FromTo,
    Set,
}
const KINDS: [(&str, Kind); 4] = [("to", Kind::To), ("from", Kind::From), ("fromTo", Kind::FromTo), ("set", Kind::Set)];

fn make(rt: &Runtime, it: &mut Interp, kind: Kind, a: &[Value], tl: Option<usize>) -> R<(usize, Value, Value)> {
    let (v1, v2) = (arg(a, 1), arg(a, 2));
    // Legacy GSAP 2 signature: a numeric duration precedes the vars.
    if let (Value::Num(d), Value::Obj(_)) = (&v1, &v2) {
        let o = it.new_object();
        it.set(&o, "duration", Value::Num(*d))?;
        let mut rest = vec![arg(a, 0)];
        rest.extend(a.iter().skip(2).cloned());
        let last = if kind == Kind::FromTo { 2 } else { 1 };
        let merged = rt.merge(it, &[arg(&rest, last), o])?;
        if let Some(s) = rest.get_mut(last) {
            *s = merged;
        }
        return make(rt, it, kind, &rest, tl);
    }
    let (from, to, pos) = match kind {
        Kind::To | Kind::Set => (None, Some(&v1), v2.clone()),
        Kind::From => (Some(&v1), None, v2.clone()),
        Kind::FromTo => (Some(&v1), Some(&v2), arg(a, 3)),
    };
    let (id, js) = rt.tween(it, &arg(a, 0), from, to, tl, kind == Kind::Set)?;
    Ok((id, js, pos))
}

fn add_child(rt: &Runtime, tl: usize, v: &Value, pos: &Value) {
    if let Some(id) = id_of(v) {
        let at = rt.position(tl, pos, Some(id));
        rt.insert(tl, id, at);
    } else if v.is_function() {
        let a = Anim { scale: 1.0, callbacks: vec![("onStart".into(), v.clone(), Vec::new())], ..Anim::default() };
        let (id, _) = rt.new_anim(a);
        let at = rt.position(tl, pos, None);
        rt.insert(tl, id, at);
    } else if let Some(list) = v.as_array() {
        let at = Value::Num(rt.position(tl, pos, None));
        for x in &list {
            add_child(rt, tl, x, &at);
        }
    } else if let Value::Str(s) = v {
        let at = rt.position(tl, pos, None);
        rt.with(tl, |a| {
            a.labels.retain(|l| l.0 != **s);
            a.labels.push((s.to_string(), at));
        });
    }
}

fn install_proto(it: &mut Interp, rt: &Rc<Runtime>) {
    let p = it.new_object();
    *rt.proto.borrow_mut() = p.clone();
    for (name, kind) in KINDS {
        method(it, rt, &p, &[name], move |rt, it, this, a| {
            if let Some(tl) = id_of(this) {
                let (id, _, pos) = make(rt, it, kind, a, Some(tl))?;
                let at = rt.position(tl, &pos, Some(id));
                rt.insert(tl, id, at);
            }
            Ok(this.clone())
        });
    }
    method(it, rt, &p, &["add"], |rt, _, this, a| {
        if let Some(tl) = id_of(this) {
            add_child(rt, tl, &arg(a, 0), &arg(a, 1));
        }
        Ok(this.clone())
    });
    method(it, rt, &p, &["addLabel"], |rt, _, this, a| {
        if let Some(tl) = id_of(this) {
            add_child(rt, tl, &Value::str(&arg(a, 0).to_js_string()), &arg(a, 1));
        }
        Ok(this.clone())
    });
    method(it, rt, &p, &["call"], |rt, _, this, a| {
        if let Some(tl) = id_of(this) {
            add_child(rt, tl, &arg(a, 0), &arg(a, 2));
            let args = arg(a, 1).as_array().unwrap_or_default();
            if let Some(c) = rt.with(tl, |t| t.recent) {
                rt.with(c, |c| c.callbacks.iter_mut().for_each(|cb| cb.2.clone_from(&args)));
            }
        }
        Ok(this.clone())
    });
    let chain: &[&str] =
        &["addPause", "removePause", "invalidate", "render", "play", "resume", "tweenTo", "tweenFromTo"];
    method(it, rt, &p, chain, |_, _, this, _| Ok(this.clone()));
    method(it, rt, &p, &["pause", "seek", "restart"], |rt, _, this, a| {
        if let (Some(id), Some(t)) = (id_of(this), opt_num(&arg(a, 0))) {
            rt.with(id, |x| x.cursor = t);
        }
        Ok(this.clone())
    });
    method(it, rt, &p, &["kill", "clear"], |rt, _, this, _| {
        if let Some(id) = id_of(this) {
            if rt.with(id, |a| a.timeline) {
                rt.with(id, |a| a.children.clear());
            } else {
                rt.with(id, |a| a.killed = true);
                rt.detach(id);
            }
        }
        Ok(this.clone())
    });
    method(it, rt, &p, &["then"], |_, it, _, a| {
        let f = arg(a, 0);
        if f.is_function() { it.call(&f, &Value::Undefined, &[]) } else { Ok(Value::Undefined) }
    });
    method(it, rt, &p, &["eventCallback"], |rt, _, this, a| {
        if let (Some(id), name) = (id_of(this), arg(a, 0).to_js_string()) {
            rt.with(id, |x| {
                x.callbacks.retain(|c| c.0 != name);
                if arg(a, 1).is_function() {
                    x.callbacks.push((name, arg(a, 1), arg(a, 2).as_array().unwrap_or_default()));
                }
            });
        }
        Ok(this.clone())
    });
    method(it, rt, &p, &["targets"], |rt, it, this, _| {
        let t = id_of(this).map(|id| rt.with(id, |a| a.targets.clone())).unwrap_or_default();
        Ok(it.new_array(t))
    });
    let labels = {
        let rt = rt.clone();
        it.native("labels", move |it, this, _| {
            let list = id_of(this).map(|id| rt.with(id, |a| a.labels.clone())).unwrap_or_default();
            let o = it.new_object();
            for (name, at) in list {
                it.set(&o, &name, Value::Num(at))?;
            }
            Ok(o)
        })
    };
    it.define_accessor(&p, "labels", Some(labels), None);
    method(it, rt, &p, &["getChildren", "getTweensOf"], |rt, it, this, _| {
        let c = id_of(this).map(|id| rt.with(id, |a| a.children.clone())).unwrap_or_default();
        let c = c.into_iter().map(|c| rt.with(c, |a| a.js.clone())).collect();
        Ok(it.new_array(c))
    });
    method(it, rt, &p, &["recent"], |rt, _, this, _| {
        let r = id_of(this).and_then(|id| rt.with(id, |a| a.recent));
        Ok(r.map_or(Value::Undefined, |r| rt.with(r, |a| a.js.clone())))
    });
    const ACCESSORS: [&str; 15] = [
        "time",
        "totalTime",
        "rawTime",
        "progress",
        "totalProgress",
        "duration",
        "totalDuration",
        "startTime",
        "endTime",
        "timeScale",
        "repeat",
        "repeatDelay",
        "yoyo",
        "paused",
        "reversed",
    ];
    for name in ACCESSORS {
        method(it, rt, &p, &[name], move |rt, _, this, a| {
            let Some(id) = id_of(this) else { return Ok(Value::Undefined) };
            let d = rt.duration(id);
            let Some(v) = a.first() else {
                let x = rt
                    .with(id, |a| (a.cursor, a.start, a.scale, a.repeat, a.repeat_delay, a.yoyo, a.paused, a.reversed));
                return Ok(match name {
                    "progress" | "totalProgress" => Value::Num(if d > 0.0 { (x.0 / d).clamp(0.0, 1.0) } else { 1.0 }),
                    "duration" => Value::Num(d),
                    "totalDuration" => Value::Num(rt.total(id)),
                    "startTime" => Value::Num(x.1),
                    "endTime" => Value::Num(rt.end(id)),
                    "timeScale" => Value::Num(x.2),
                    "repeat" => Value::Num(x.3),
                    "repeatDelay" => Value::Num(x.4),
                    "yoyo" => Value::Bool(x.5),
                    "paused" => Value::Bool(x.6),
                    "reversed" => Value::Bool(x.7),
                    _ => Value::Num(x.0),
                });
            };
            let n = opt_num(v).unwrap_or(0.0);
            rt.with(id, |x| match name {
                "progress" | "totalProgress" => x.cursor = n * d,
                "duration" | "totalDuration" if n > 0.0 && d > 0.0 => {
                    if x.timeline {
                        x.scale *= d / n;
                    } else {
                        x.pieces.iter_mut().for_each(|p| (p.u0, p.u1) = (p.u0 * n / d, p.u1 * n / d));
                        x.dur = n;
                    }
                }
                "startTime" => x.start = n,
                "timeScale" if n > 0.0 => x.scale = n,
                "repeat" => x.repeat = n,
                "repeatDelay" => x.repeat_delay = n.max(0.0),
                "yoyo" => x.yoyo = v.truthy(),
                "paused" => x.paused = v.truthy(),
                "reversed" => x.reversed = v.truthy(),
                "time" | "totalTime" => x.cursor = n,
                _ => {}
            });
            Ok(this.clone())
        });
    }
    method(it, rt, &p, &["reverse"], |rt, _, this, _| {
        if let Some(id) = id_of(this) {
            rt.with(id, |a| a.reversed = true);
        }
        Ok(this.clone())
    });
}

pub(super) fn install(it: &mut Interp, rt: &Rc<Runtime>) {
    install_proto(it, rt);
    let g = it.new_object();
    let eases = it.new_object();
    it.set_global("@@eases", eases);
    for (name, kind) in KINDS {
        method(it, rt, &g, &[name], move |rt, it, _, a| Ok(make(rt, it, kind, a, None)?.1));
    }
    method(it, rt, &g, &["timeline"], |rt, it, _, a| {
        let vars = arg(a, 0);
        let delay = if vars.is_nullish() { None } else { opt_num(&it.get(&vars, "delay")?) }.unwrap_or(0.0);
        let t = Anim { timeline: true, scale: 1.0, delay, start: delay, vars: vars.clone(), ..Anim::default() };
        Ok(rt.finish(it, t, &vars)?.1)
    });
    method(it, rt, &g, &["delayedCall"], |rt, _, _, a| {
        let start = opt_num(&arg(a, 0)).unwrap_or(0.0);
        let cb = ("onStart".to_string(), arg(a, 1), arg(a, 2).as_array().unwrap_or_default());
        Ok(rt.new_anim(Anim { scale: 1.0, start, delay: start, callbacks: vec![cb], ..Anim::default() }).1)
    });
    method(it, rt, &g, &["defaults"], |rt, it, _, a| {
        let old = rt.defaults.borrow().clone();
        let new = rt.merge(it, &[old, arg(a, 0)])?;
        *rt.defaults.borrow_mut() = new.clone();
        Ok(new)
    });
    method(it, rt, &g, &["registerPlugin", "config"], |_, _, _, _| Ok(Value::Undefined));
    method(it, rt, &g, &["killTweensOf"], |rt, it, _, a| {
        let tgts = rt.target(it, &arg(a, 0));
        for x in rt.anims.borrow_mut().iter_mut() {
            x.pieces.iter_mut().filter(|p| tgts.contains(&p.tgt)).for_each(|p| p.prop.clear());
        }
        Ok(Value::Undefined)
    });
    let effects = it.new_object();
    let _ = it.set(&g, "effects", effects.clone());
    method(it, rt, &g, &["registerEffect"], move |rt, it, _, a| {
        let cfg = arg(a, 0);
        let (name, f, defaults) = (it.get(&cfg, "name")?, it.get(&cfg, "effect")?, it.get(&cfg, "defaults")?);
        let name = name.to_js_string();
        let run = move |rt: &Rc<Runtime>, it: &mut Interp, a: &[Value]| {
            let nodes = rt.target(it, &arg(a, 0));
            let list = nodes.into_iter().map(|t| rt.target_js(it, t)).collect();
            let list = it.new_array(list);
            let vars = rt.merge(it, &[defaults.clone(), arg(a, 1)])?;
            it.call(&f, &Value::Undefined, &[list, vars])
        };
        let r2 = run.clone();
        method(it, rt, &effects, &[&name], move |rt, it, _, a| run(rt, it, a));
        let proto = rt.proto.borrow().clone();
        method(it, rt, &proto, &[&name], move |rt, it, this, a| {
            let v = r2(rt, it, a)?;
            if let Some(tl) = id_of(this) {
                add_child(rt, tl, &v, &arg(a, 2));
            }
            Ok(this.clone())
        });
        Ok(Value::Undefined)
    });
    method(it, rt, &g, &["getProperty"], |rt, it, _, a| {
        let Some(t) = rt.target(it, &arg(a, 0)).first().copied() else { return Ok(Value::Undefined) };
        let p = canonical_property(&arg(a, 1).to_js_string()).into_iter().next().unwrap_or_default();
        let v = rt.current_or(it, t, &p, None);
        Ok(match (opt_num(&arg(a, 2)), arg(a, 2)) {
            (None, Value::Str(u)) => Value::str(&format!("{}{u}", json_to_js(&v).to_js_string())),
            _ => json_to_js(&v),
        })
    });
    method(it, rt, &g, &["getTweensOf"], |_, it, _, _| Ok(it.new_array(Vec::new())));
    method(it, rt, &g, &["quickSetter", "quickTo"], |rt, it, _, a| {
        let (t, p, unit) = (arg(a, 0), arg(a, 1).to_js_string(), arg(a, 2));
        let rt = rt.clone();
        Ok(it.native("setter", move |it, _, a| {
            let o = it.new_object();
            let v = match (&unit, arg(a, 0)) {
                (Value::Str(u), v) => Value::str(&format!("{}{u}", v.to_js_string())),
                (_, v) => v,
            };
            it.set(&o, &p, v)?;
            make(&rt, it, Kind::Set, &[t.clone(), o], None).map(|r| r.1)
        }))
    });
    method(it, rt, &g, &["parseEase"], |rt, it, _, a| {
        let e = rt.ease(it, &arg(a, 0)).unwrap_or_else(|| Rc::new(Ease::Linear));
        let name = e.to_css_or_gsap_string();
        let f = it.native("ease", move |_, _, a| Ok(Value::Num(e.eval(arg(a, 0).to_num()))));
        it.set(&f, "@@ease", Value::str(&name))?;
        Ok(f)
    });
    method(it, rt, &g, &["context", "matchMedia"], |rt, it, _, a| {
        let ctx = it.new_object();
        method(it, rt, &ctx, &["add"], |_, it, this, a| {
            if let Some(f) = a.iter().find(|f| f.is_function()) {
                it.call(f, this, std::slice::from_ref(this))?;
            }
            Ok(this.clone())
        });
        method(it, rt, &ctx, &["revert", "kill"], |_, _, this, _| Ok(this.clone()));
        if arg(a, 0).is_function() {
            it.call(&arg(a, 0), &ctx, std::slice::from_ref(&ctx))?;
        }
        Ok(ctx)
    });
    let benign = |it: &mut Interp, names: &[&str]| {
        let o = it.new_object();
        method(it, rt, &o, names, |_, _, this, _| Ok(this.clone()));
        o
    };
    let ticker = benign(it, &["add", "remove", "lagSmoothing", "fps", "sleep", "wake"]);
    let _ = it.set(&g, "ticker", ticker);
    let global = benign(it, &["pause", "play", "clear", "time", "add", "timeScale"]);
    let _ = it.set(&g, "globalTimeline", global);
    for n in [
        "ScrollTrigger",
        "DrawSVGPlugin",
        "MotionPathPlugin",
        "TextPlugin",
        "ScrambleTextPlugin",
        "MorphSVGPlugin",
        "Flip",
        "CSSPlugin",
        "EasePack",
    ] {
        let o = benign(it, &["create", "refresh", "register", "config", "getAll", "kill"]);
        it.set_global(n, o);
    }
    let ce = it.new_object();
    method(it, rt, &ce, &["create"], |_, it, _, a| {
        let eases = it.global("@@eases");
        it.set(&eases, &arg(a, 0).to_js_string(), Value::str(&arg(a, 1).to_js_string()))?;
        Ok(arg(a, 0))
    });
    it.set_global("CustomEase", ce);
    install_utils(it, rt, &g);
    install_split(it, rt);
    for n in ["gsap", "TweenMax", "TweenLite"] {
        it.set_global(n, g.clone());
    }
}

/// `f` applied now when the value argument is present, else returned as a reusable function (GSAP utils currying).
fn curry(it: &mut Interp, a: &[Value], arity: usize, f: impl Fn(&mut Interp, &[Value], &Value) -> R + 'static) -> R {
    if let Some(v) = a.get(arity) {
        return f(it, a, v);
    }
    let bound = a.to_vec();
    Ok(it.native("util", move |it, _, x| f(it, &bound, &arg(x, 0))))
}

fn install_utils(it: &mut Interp, rt: &Rc<Runtime>, g: &Value) {
    let u = it.new_object();
    let _ = it.set(g, "utils", u.clone());
    method(it, rt, &u, &["toArray"], |rt, it, _, a| {
        if let Some(l) = arg(a, 0).as_array() {
            return Ok(it.new_array(l));
        }
        let scope = resolve_nodes(it, &rt.host, &arg(a, 1), None).first().copied();
        let l = resolve_nodes(it, &rt.host, &arg(a, 0), scope).into_iter().map(|n| it.host("element", n)).collect();
        Ok(it.new_array(l))
    });
    method(it, rt, &u, &["selector"], |rt, it, _, a| {
        let (rt, scope) = (rt.clone(), resolve_nodes(it, &rt.host, &arg(a, 0), None).first().copied());
        Ok(it.native("selector", move |it, _, a| {
            let l = resolve_nodes(it, &rt.host, &arg(a, 0), scope).into_iter().map(|n| it.host("element", n)).collect();
            Ok(it.new_array(l))
        }))
    });
    method(it, rt, &u, &["clamp"], |_, it, _, a| {
        curry(it, a, 2, |_, a, v| Ok(Value::Num(v.to_num().min(arg(a, 1).to_num()).max(arg(a, 0).to_num()))))
    });
    method(it, rt, &u, &["normalize"], |_, it, _, a| {
        curry(it, a, 2, |_, a, v| {
            let (lo, hi) = (arg(a, 0).to_num(), arg(a, 1).to_num());
            Ok(Value::Num(if hi == lo { 0.0 } else { (v.to_num() - lo) / (hi - lo) }))
        })
    });
    method(it, rt, &u, &["mapRange"], |_, it, _, a| {
        curry(it, a, 4, |_, a, v| {
            let n = |i| arg(a, i).to_num();
            let p = if n(1) == n(0) { 0.0 } else { (v.to_num() - n(0)) / (n(1) - n(0)) };
            Ok(Value::Num(n(2) + (n(3) - n(2)) * p))
        })
    });
    method(it, rt, &u, &["interpolate"], |_, it, _, a| {
        curry(it, a, 2, |_, a, v| {
            let p = v.to_num();
            if let Some(l) = arg(a, 0).as_array() {
                let x = p.clamp(0.0, 1.0) * l.len().saturating_sub(1) as f64;
                let (i, b) = (x.floor() as usize, x.ceil() as usize);
                let r = interpolate(&js_to_json(&arg(&l, i)), &js_to_json(&arg(&l, b)), x.fract());
                return Ok(r.map_or_else(|| arg(&l, i), |r| json_to_js(&r)));
            }
            let r = interpolate(&js_to_json(&arg(a, 0)), &js_to_json(&arg(a, 1)), p);
            Ok(r.map_or_else(|| arg(a, usize::from(p >= 0.5)), |r| json_to_js(&r)))
        })
    });
    method(it, rt, &u, &["random"], |rt, it, _, a| {
        let (rt, a) = (rt.clone(), a.to_vec());
        let list = arg(&a, 0).as_array();
        let lazy = arg(&a, if list.is_some() { 1 } else { 3 }).truthy() || matches!(arg(&a, 2), Value::Bool(true));
        let f = move || {
            if let Some(l) = &list {
                return arg(l, (rt.random() * l.len() as f64) as usize);
            }
            let (lo, hi) = (arg(&a, 0).to_num(), arg(&a, 1).to_num());
            let v = lo + (hi - lo) * rt.random();
            Value::Num(match arg(&a, 2) {
                Value::Num(s) if s > 0.0 => ((v / s).round() * s * 1e6).round() / 1e6,
                _ => v,
            })
        };
        Ok(if lazy { it.native("random", move |_, _, _| Ok(f())) } else { f() })
    });
    method(it, rt, &u, &["snap"], |_, it, _, a| {
        curry(it, a, 1, |it, a, v| Ok(snap_to(it, &arg(a, 0), v.to_num()).map_or_else(|| v.clone(), Value::Num)))
    });
    for (name, yoyo) in [("wrap", false), ("wrapYoyo", true)] {
        method(it, rt, &u, &[name], move |_, it, _, a| {
            let list = arg(a, 0).as_array();
            curry(it, a, if list.is_some() { 1 } else { 2 }, move |_, a, v| {
                let list = arg(a, 0).as_array();
                let (lo, hi) = match &list {
                    Some(l) => (0.0, l.len() as f64 - f64::from(u8::from(yoyo))),
                    None => (arg(a, 0).to_num(), arg(a, 1).to_num()),
                };
                let span = (hi - lo).max(1e-9);
                let x = if yoyo {
                    let m = (v.to_num() - lo).rem_euclid(span * 2.0);
                    lo + if m > span { span * 2.0 - m } else { m }
                } else {
                    lo + (v.to_num() - lo).rem_euclid(span)
                };
                Ok(list.map_or(Value::Num(x), |l| arg(&l, x as usize)))
            })
        });
    }
    method(it, rt, &u, &["distribute"], |rt, it, _, a| {
        let (rt, cfg) = (rt.clone(), arg(a, 0));
        Ok(it.native("distribute", move |it, _, a| {
            let l = rt.distribute(it, &cfg, &arg(a, 2).as_array().unwrap_or_default())?;
            Ok(Value::Num(l.get(arg(a, 0).to_num() as usize).copied().unwrap_or(0.0)))
        }))
    });
    method(it, rt, &u, &["pipe"], |_, it, _, a| {
        let fs = a.to_vec();
        Ok(it.native("pipe", move |it, _, a| fs.iter().try_fold(arg(a, 0), |v, f| it.call(f, &Value::Undefined, &[v]))))
    });
    method(it, rt, &u, &["unitize"], |_, it, _, a| {
        let (f, unit) = (arg(a, 0), arg(a, 1).to_js_string());
        Ok(it.native("unitize", move |it, _, a| {
            let v = it.call(
                &f,
                &Value::Undefined,
                &[Value::Num(arg(a, 0).to_js_string().trim_end_matches(char::is_alphabetic).parse().unwrap_or(0.0))],
            )?;
            Ok(Value::str(&format!("{}{unit}", v.to_js_string())))
        }))
    });
    method(it, rt, &u, &["shuffle"], |rt, _, _, a| {
        if let Value::Obj(o) = arg(a, 0)
            && let ObjectKind::Array(l) = &mut o.borrow_mut().kind
        {
            for i in (1..l.len()).rev() {
                l.swap(i, (rt.random() * (i + 1) as f64) as usize);
            }
        }
        Ok(arg(a, 0))
    });
    method(it, rt, &u, &["splitColor"], |_, it, _, a| {
        let c = parse_color(&arg(a, 0).to_js_string()).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        Ok(it.new_array(c.iter().take(3).map(|v| Value::Num((v * 255.0).round())).collect()))
    });
}

/// `SplitText`: wraps words (and characters) of each target in inline-block elements.
fn install_split(it: &mut Interp, rt: &Rc<Runtime>) {
    let build = |rt: &Rc<Runtime>, it: &mut Interp, out: &Value, a: &[Value]| -> R {
        let vars = arg(a, 1);
        let read = |it: &mut Interp, k: &str| if is_plain(&vars) { it.get(&vars, k) } else { Ok(Value::Undefined) };
        let ty = read(it, "type")?;
        let ty = if ty.is_nullish() { "chars,words,lines".to_string() } else { ty.to_js_string() };
        let class =
            |it: &mut Interp, k: &str| read(it, k).map(|v| if v.truthy() { v.to_js_string() } else { String::new() });
        let (cc, wc) = (class(it, "charsClass")?, class(it, "wordsClass")?);
        let (mut chars, mut words, mut lines) = (Vec::new(), Vec::new(), Vec::new());
        for n in resolve_nodes(it, &rt.host, &arg(a, 0), None) {
            let mut dom = rt.host.dom.borrow_mut();
            let texts: Vec<NodeId> = dom.descendants(n).into_iter().filter(|c| !dom.is_element(*c)).collect();
            for t in texts {
                let text = dom.text_content(t);
                let Some(parent) = dom.parent(t).filter(|_| !text.trim().is_empty()) else { continue };
                let wrap = |dom: &mut crate::dom::Dom, class: &str| {
                    let e = dom.create_element("span");
                    dom.set_attr(e, "style", "display: inline-block; position: relative");
                    if !class.is_empty() {
                        dom.set_attr(e, "class", class);
                    }
                    e
                };
                for (i, part) in text.split_inclusive(char::is_whitespace).enumerate() {
                    let word = part.trim_end();
                    if !word.is_empty() {
                        let w = wrap(&mut dom, &wc);
                        dom.insert_before(parent, w, Some(t));
                        words.push(w);
                        if ty.contains("char") {
                            for c in word.chars() {
                                let e = wrap(&mut dom, &cc);
                                let ct = dom.create_text(c.encode_utf8(&mut [0; 4]));
                                dom.append_child(e, ct);
                                dom.append_child(w, e);
                                chars.push(e);
                            }
                        } else {
                            let wt = dom.create_text(word);
                            dom.append_child(w, wt);
                        }
                    }
                    if word.len() < part.len() && (i > 0 || !word.is_empty()) {
                        let s = dom.create_text(" ");
                        dom.insert_before(parent, s, Some(t));
                    }
                }
                dom.detach(t);
            }
            drop(dom);
            rt.host.version.set(rt.host.version.get() + 1);
            lines.push(n);
        }
        for (k, list) in [("chars", chars), ("words", words), ("lines", lines)] {
            let list = if ty.contains(k.trim_end_matches('s')) { list } else { Vec::new() };
            let list = list.into_iter().map(|n| it.host("element", n)).collect();
            let list = it.new_array(list);
            it.set(out, k, list)?;
        }
        method(it, rt, out, &["revert", "split"], |_, _, this, _| Ok(this.clone()));
        let cb = read(it, "onSplit")?;
        if cb.is_function() {
            it.call(&cb, out, std::slice::from_ref(out))?;
        }
        Ok(out.clone())
    };
    let r = rt.clone();
    let ctor = it.native("SplitText", move |it, this, a| build(&r, it, this, a));
    let r = rt.clone();
    let create = it.native("create", move |it, _, a| {
        let o = it.new_object();
        build(&r, it, &o, a)
    });
    let _ = it.set(&ctor, "create", create);
    it.set_global("SplitText", ctor);
}

#[cfg(test)]
mod tests {
    use super::super::{ScriptEnv, ScriptOutcome, run_scripts};
    use crate::anim::sample_track;
    use crate::dom::Dom;
    use std::rc::Rc;

    fn run(script: &str) -> (Dom, ScriptOutcome) {
        let html = format!(
            "<div id=a class=b></div><div id=c class=b></div><div id=d class=b>0</div><script>\
             const tl = gsap.timeline({{paused:true}}); window.__timelines = {{m: tl}};\n{script}</script>"
        );
        let mut dom = Dom::parse(&html);
        let env = ScriptEnv {
            viewport: (1920.0, 1080.0),
            fps: 10.0,
            duration: 10.0,
            variables: Default::default(),
            computed: Rc::new(|_, _, p| (p == "opacity").then(|| "1".to_string())),
            rect: Rc::new(|_, _| None),
            timeline_offset: Rc::new(|_| 0.0),
        };
        let out = run_scripts(&mut dom, env);
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        (dom, out)
    }

    fn at(r: &(Dom, ScriptOutcome), id: &str, prop: &str, t: f64) -> serde_json::Value {
        let n = r.0.element_by_id(id).expect("id");
        let keys = r.1.tracks.get(&(n, prop.to_string())).unwrap_or_else(|| panic!("no {prop}: {:?}", r.1.tracks));
        sample_track(keys, t).expect("value")
    }

    fn near(v: serde_json::Value, want: f64) {
        assert!((v.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-3, "{v} != {want}");
    }

    #[test]
    fn position_parameters() {
        let r = run("tl.to('#a',{x:10,duration:1,ease:'none'}).to('#a',{y:10,duration:1,ease:'none'},'<0.5')\
            .addLabel('l','+=0.5').to('#c',{x:10,duration:1,ease:'none'},'l+=1').to('#c',{y:4,duration:1,ease:'none'},'-=0.5');");
        near(at(&r, "a", "y", 1.0), 5.0);
        near(at(&r, "c", "x", 3.5), 5.0);
        near(at(&r, "c", "y", 4.0), 2.0);
        near(r.1.timelines[0].1.into(), 4.5);
    }

    #[test]
    fn chains_from_and_set() {
        let r =
            run("tl.from('#a',{opacity:0,duration:1,ease:'none'},1).to('#a',{opacity:.5,duration:1,ease:'none'},3)\
            .set('#c',{x:7},2).fromTo('#c',{y:1},{y:'+=2',duration:1,ease:'none'},1);");
        near(at(&r, "a", "opacity", 0.5), 0.0);
        near(at(&r, "a", "opacity", 2.5), 1.0);
        near(at(&r, "a", "opacity", 3.5), 0.75);
        near(at(&r, "c", "x", 1.9), 0.0);
        near(at(&r, "c", "x", 2.1), 7.0);
        near(at(&r, "c", "y", 2.0), 3.0);
    }

    #[test]
    fn stagger_repeat_yoyo_and_nesting() {
        let r = run("tl.to('.b',{x:10,duration:1,ease:'none',stagger:.5}); const n = gsap.timeline();\
            n.to('#a',{y:10,duration:1,ease:'none',repeat:1,yoyo:true}); tl.add(n, 4);");
        near(at(&r, "d", "x", 1.5), 5.0);
        near(at(&r, "a", "y", 4.5), 5.0);
        near(at(&r, "a", "y", 5.0), 10.0);
        near(at(&r, "a", "y", 5.75), 2.5);
    }

    #[test]
    fn on_update_counter_text() {
        let r = run("const o={v:0}; tl.to(o,{v:100,duration:1,ease:'none',\
            onUpdate(){document.querySelector('#d').textContent=''+(o.v|0);}},1);");
        assert_eq!(at(&r, "d", "text", 1.5), "50");
        assert_eq!(at(&r, "d", "text", 5.0), "100");
    }
}
