//! Layout solver: block, inline (wrapping), flex, grid, absolute positioning.
//!
//! Boxes are solved relative to an ancestor box and only turned into stage coordinates at the end.
//! Every solver runs either as a cached measurement or as the single final pass that stores boxes,
//! which keeps nested flex/grid content linear in the number of distinct sizes.
use std::collections::{HashMap, HashSet};

use super::cascade::StyleMap;
use super::text::{font_metrics, measure_text, transform_text};
use super::{
    Align, ComputedStyle, Dim, Display, FlexDirection, FlexWrap, GridPlacement, LenPct, Position,
    TextAlignCss, TrackSize, TransformParts, WhiteSpace,
};
use crate::api::HfRect;
use crate::dom::{Dom, NodeId, NodeKind};

const MAX_DEPTH: usize = 96;
const MAX_GRID_LINE: i32 = 500;
const MAX_GRID_SPAN: usize = 100;
const EPS: f64 = 0.01;

/// One laid-out run of text belonging directly to an element's own text nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// Whitespace-collapsed, `text-transform`ed text.
    pub text: String,
    /// Left edge in stage coordinates (untransformed).
    pub x: f64,
    /// Baseline in stage coordinates.
    pub baseline: f64,
    pub width: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutBox {
    /// Border box in stage coordinates, ignoring all CSS transforms.
    pub rect: HfRect,
    /// Content box in stage coordinates.
    pub content: HfRect,
    pub lines: Vec<TextLine>,
}

#[derive(Clone, Debug, Default)]
pub struct LayoutTree {
    /// Indexed by `NodeId`; `None` for `display:none` subtrees, non-elements, detached nodes.
    pub boxes: Vec<Option<LayoutBox>>,
}

impl LayoutTree {
    pub fn get(&self, n: NodeId) -> Option<&LayoutBox> {
        self.boxes.get(n).and_then(Option::as_ref)
    }
}

/// Lays out `stage` (its border box at `(0,0)`, forced to `viewport` when its size is auto).
/// `intrinsic(node)` returns the natural size of replaced elements (`img`, `video`, `svg`, ...).
/// SVG internals are not laid out (only the `<svg>` box itself).
pub fn layout(
    dom: &Dom,
    styles: &StyleMap,
    stage: NodeId,
    viewport: (f64, f64),
    intrinsic: &dyn Fn(NodeId) -> Option<(f64, f64)>,
) -> LayoutTree {
    let mut solver = Solver {
        dom,
        styles,
        stage,
        intrinsic,
        rel: vec![None; dom.nodes.len()],
        lines: Vec::new(),
        pending: Vec::new(),
        widths: vec![None; dom.nodes.len()],
        measured: HashMap::new(),
        depth: 0,
    };
    let Some(style) = styles.get(stage) else {
        return LayoutTree { boxes: vec![None; dom.nodes.len()] };
    };
    if style.display == Display::None {
        return LayoutTree { boxes: vec![None; dom.nodes.len()] };
    }
    let (vw, vh) = viewport;
    let w = match style.width {
        Dim::Auto => vw,
        _ => solver.used_width(stage, vw, Some(vh), true),
    };
    let w = solver.clamp_w(stage, w, vw);
    let h = solver.definite_height(stage, w, vw, Some(vh)).unwrap_or(vh);
    let h = solver.clamp_h(stage, h, vw, Some(vh));
    solver.solve(stage, w, Some(h), vw, true);
    solver.rel[stage] = Some(Rel { origin: stage, x: 0.0, y: 0.0, w, h, cbw: vw });
    solver.finish()
}

#[derive(Clone, Copy)]
struct Rel {
    /// Box the offset is relative to: always a DOM ancestor (or the node itself for the stage).
    origin: NodeId,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// Percentage basis of the padding.
    cbw: f64,
}

#[derive(Clone, Copy, Default)]
struct Solved {
    h: f64,
    first_baseline: Option<f64>,
    last_baseline: Option<f64>,
}

/// Out-of-flow box waiting for its containing block to be solved.
#[derive(Clone, Copy)]
struct Pending {
    node: NodeId,
    containing: NodeId,
    origin: NodeId,
    /// Static position relative to `origin`.
    at: [f64; 2],
    /// Fraction of the margin box placed before `at` (flex/grid centring of static positions).
    align: [f64; 2],
}

/// Flow child of a container: an element, or consecutive text forming an anonymous box.
#[derive(Clone, Debug)]
enum Kid {
    Elem(NodeId),
    Anon(Vec<NodeId>),
}

struct FlexItem {
    kid: Kid,
    margin: [f64; 4],
    auto: [bool; 4],
    base: f64,
    min: f64,
    max: f64,
    main: f64,
    cross: f64,
    grow: f64,
    shrink: f64,
    align: Align,
}

struct GridItem {
    kid: Kid,
    col: (usize, usize),
    row: (usize, usize),
    margin: [f64; 4],
    auto: [bool; 4],
}

struct Contribution {
    start: usize,
    span: usize,
    min: f64,
    max: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Space {
    Definite(f64),
    Min,
    Max,
}

#[derive(Clone, Debug)]
enum Tok {
    Word { owner: NodeId, text: String, w: f64 },
    Blank { owner: NodeId, w: f64, breakable: bool, preserved: bool },
    Newline,
    Open(NodeId, f64),
    Close(f64),
    Atom { node: NodeId, w: f64, min: f64, max: f64 },
    FloatRight(NodeId),
    OutOfFlow(NodeId),
}

impl Tok {
    fn is_content(&self) -> bool {
        match self {
            Tok::Word { .. } | Tok::Newline | Tok::Atom { .. } => true,
            Tok::Blank { preserved, .. } => *preserved,
            Tok::Open(_, w) | Tok::Close(w) => *w != 0.0,
            Tok::OutOfFlow(_) | Tok::FloatRight(_) => false,
        }
    }
}

enum Piece {
    Text { owner: NodeId, text: String, x: f64, w: f64 },
    Atom { node: NodeId, x: f64, solved: Solved, size: (f64, f64), margin: [f64; 4] },
}

type MeasureKey = (NodeId, u64, u64, u64);

struct Solver<'a> {
    dom: &'a Dom,
    styles: &'a StyleMap,
    stage: NodeId,
    intrinsic: &'a dyn Fn(NodeId) -> Option<(f64, f64)>,
    rel: Vec<Option<Rel>>,
    /// `(owner, origin, line relative to origin)`.
    lines: Vec<(NodeId, NodeId, TextLine)>,
    pending: Vec<Pending>,
    widths: Vec<Option<(f64, f64)>>,
    measured: HashMap<MeasureKey, Solved>,
    depth: usize,
}

fn side(d: Dim, basis: f64) -> f64 {
    match d {
        Dim::Len(l) => l.resolve(basis),
        _ => 0.0,
    }
}

/// Length against a possibly indefinite basis.
fn definite(l: LenPct, basis: Option<f64>) -> Option<f64> {
    match basis {
        Some(b) => Some(l.resolve(b)),
        None => (l.pct == 0.0).then_some(l.px),
    }
}

fn collapse(a: f64, b: f64) -> f64 {
    a.max(b).max(0.0) + a.min(b).min(0.0)
}

fn pick(own: Align, inherited: Align) -> Align {
    if own == Align::Normal { inherited } else { own }
}

/// Leading offset and extra spacing between `n` items for `free` leftover space.
fn distribute(align: Align, free: f64, n: usize) -> (f64, f64) {
    let count = n.max(1) as f64;
    match align {
        Align::Center => (free / 2.0, 0.0),
        Align::End => (free, 0.0),
        Align::SpaceBetween if n > 1 && free > 0.0 => (0.0, free / (count - 1.0)),
        Align::SpaceAround if free > 0.0 => (free / count / 2.0, free / count),
        Align::SpaceEvenly if free > 0.0 => (free / (count + 1.0), free / (count + 1.0)),
        Align::SpaceAround | Align::SpaceEvenly => (free / 2.0, 0.0),
        _ => (0.0, 0.0),
    }
}

fn align_fraction(align: Align) -> f64 {
    match align {
        Align::Center | Align::SpaceAround | Align::SpaceEvenly => 0.5,
        Align::End => 1.0,
        _ => 0.0,
    }
}

impl<'a> Solver<'a> {
    fn finish(self) -> LayoutTree {
        let mut boxes: Vec<Option<LayoutBox>> = vec![None; self.dom.nodes.len()];
        let mut stack = vec![self.stage];
        while let Some(n) = stack.pop() {
            if let Some(r) = self.rel.get(n).copied().flatten() {
                let (ox, oy) = if r.origin == n {
                    (0.0, 0.0)
                } else {
                    boxes[r.origin].as_ref().map_or((0.0, 0.0), |b| (b.rect.x, b.rect.y))
                };
                let e = self.edges(n, r.cbw);
                let (x, y) = (ox + r.x, oy + r.y);
                boxes[n] = Some(LayoutBox {
                    rect: HfRect { x, y, width: r.w, height: r.h },
                    content: HfRect {
                        x: x + e[3],
                        y: y + e[0],
                        width: (r.w - e[1] - e[3]).max(0.0),
                        height: (r.h - e[0] - e[2]).max(0.0),
                    },
                    lines: Vec::new(),
                });
            }
            stack.extend(self.dom.nodes[n].children.iter().rev().copied());
        }
        for (owner, origin, mut line) in self.lines {
            let Some((ox, oy)) = boxes[origin].as_ref().map(|b| (b.rect.x, b.rect.y)) else {
                continue;
            };
            line.x += ox;
            line.baseline += oy;
            if let Some(b) = boxes[owner].as_mut() {
                b.lines.push(line);
            }
        }
        LayoutTree { boxes }
    }

    fn style(&self, n: NodeId) -> Option<&'a ComputedStyle> {
        self.styles.get(n)
    }

    fn tag(&self, n: NodeId) -> &'a str {
        match self.dom.nodes.get(n).map(|node| &node.kind) {
            Some(NodeKind::Element(e)) => &e.tag,
            _ => "",
        }
    }

    fn attr_px(&self, n: NodeId, name: &str) -> Option<f64> {
        let NodeKind::Element(e) = &self.dom.nodes.get(n)?.kind else {
            return None;
        };
        let value = &e.attrs.iter().find(|a| a.name.eq_ignore_ascii_case(name))?.value;
        value.trim().trim_end_matches("px").parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0)
    }

    fn natural_size(&self, n: NodeId) -> Option<(f64, f64)> {
        if let Some(size) = (self.intrinsic)(n) {
            return Some(size);
        }
        let fallback = match self.tag(n) {
            "img" => (0.0, 0.0),
            "video" | "canvas" | "svg" | "iframe" | "object" | "embed" => (300.0, 150.0),
            _ => return None,
        };
        Some(match (self.attr_px(n, "width"), self.attr_px(n, "height")) {
            (Some(w), Some(h)) => (w, h),
            _ => fallback,
        })
    }

    fn is_replaced(&self, n: NodeId) -> bool {
        self.natural_size(n).is_some()
    }

    /// Border + padding widths: top, right, bottom, left.
    fn edges(&self, n: NodeId, cbw: f64) -> [f64; 4] {
        self.style(n).map_or([0.0; 4], |s| {
            std::array::from_fn(|i| s.border_width[i] + s.padding[i].resolve(cbw).max(0.0))
        })
    }

    fn margins(&self, n: NodeId, cbw: f64) -> ([f64; 4], [bool; 4]) {
        self.style(n).map_or(([0.0; 4], [false; 4]), |s| {
            (s.margin.map(|m| side(m, cbw)), s.margin.map(|m| m == Dim::Auto))
        })
    }

    fn is_out_of_flow(&self, n: NodeId) -> bool {
        self.style(n).is_some_and(|s| matches!(s.position, Position::Absolute | Position::Fixed))
    }

    fn is_transformed(&self, n: NodeId) -> bool {
        self.style(n).is_some_and(|s| {
            s.transform != TransformParts::default()
                || !s.filter.is_empty()
                || ["transform", "perspective"]
                    .iter()
                    .any(|key| s.raw.get(*key).is_some_and(|v| v != "none" && !v.is_empty()))
        })
    }

    fn containing_block(&self, n: NodeId) -> NodeId {
        let fixed = self.style(n).is_some_and(|s| s.position == Position::Fixed);
        let mut at = self.dom.nodes[n].parent;
        while let Some(p) = at {
            if p == self.stage {
                break;
            }
            let positioned = self.style(p).is_some_and(|s| s.position != Position::Static);
            if (positioned && !fixed) || self.is_transformed(p) {
                return p;
            }
            at = self.dom.nodes[p].parent;
        }
        self.stage
    }

    fn defer(&mut self, node: NodeId, origin: NodeId, at: [f64; 2], align: [f64; 2]) {
        let containing = self.containing_block(node);
        self.pending.push(Pending { node, containing, origin, at, align });
    }

    fn is_hidden(&self, n: NodeId) -> bool {
        self.style(n).is_none_or(|s| s.display == Display::None)
            || matches!(
                self.tag(n),
                "script" | "style" | "template" | "head" | "title" | "meta" | "link" | "noscript" | "audio" | "source"
            )
    }

    /// Children with `display: contents` wrappers expanded and hidden nodes removed.
    fn flat_children(&self, n: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.dom.nodes[n].children.iter().rev().copied().collect();
        while let Some(c) = stack.pop() {
            match &self.dom.nodes[c].kind {
                NodeKind::Text(_) => out.push(c),
                NodeKind::Element(_) if !self.is_hidden(c) => {
                    if self.style(c).is_some_and(|s| s.display == Display::Contents) {
                        stack.extend(self.dom.nodes[c].children.iter().rev());
                    } else {
                        out.push(c);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// In-flow flex/grid items in `order`, plus out-of-flow children.
    fn items(&self, n: NodeId) -> (Vec<Kid>, Vec<NodeId>) {
        let mut kids: Vec<Kid> = Vec::new();
        let mut out_of_flow = Vec::new();
        for c in self.flat_children(n) {
            if let NodeKind::Text(text) = &self.dom.nodes[c].kind {
                if let Some(Kid::Anon(run)) = kids.last_mut() {
                    run.push(c);
                } else if !text.trim().is_empty() {
                    kids.push(Kid::Anon(vec![c]));
                }
            } else if self.is_out_of_flow(c) {
                out_of_flow.push(c);
            } else {
                kids.push(Kid::Elem(c));
            }
        }
        kids.sort_by_key(|k| self.kid_style(k).map_or(0, |s| s.order));
        (kids, out_of_flow)
    }

    fn kid_style(&self, kid: &Kid) -> Option<&'a ComputedStyle> {
        match kid {
            Kid::Elem(n) => self.style(*n),
            Kid::Anon(_) => None,
        }
    }

    fn kid_margins(&self, kid: &Kid, cbw: f64) -> ([f64; 4], [bool; 4]) {
        match kid {
            Kid::Elem(n) => self.margins(*n, cbw),
            Kid::Anon(_) => ([0.0; 4], [false; 4]),
        }
    }

    fn kid_widths(&mut self, parent: NodeId, kid: &Kid) -> (f64, f64) {
        match kid {
            Kid::Elem(n) => self.content_widths(*n),
            Kid::Anon(run) => self.inline_widths(parent, run),
        }
    }

    fn solve_kid(&mut self, parent: NodeId, kid: &Kid, w: f64, h: Option<f64>, cb: (f64, Option<f64>)) -> Solved {
        match kid {
            Kid::Elem(n) => self.sized(*n, w, h, cb, false),
            Kid::Anon(run) => {
                let mut solved = self.inline(parent, run, (0.0, 0.0), w, None, false);
                solved.h = h.unwrap_or(solved.h);
                solved
            }
        }
    }

    fn place_kid(&mut self, parent: NodeId, kid: &Kid, at: (f64, f64), size: (f64, f64), cb: (f64, Option<f64>)) {
        match kid {
            Kid::Elem(n) => {
                self.solve(*n, size.0, Some(size.1), cb.0, true);
                self.place(*n, parent, at, size, cb);
            }
            Kid::Anon(run) => {
                self.inline(parent, run, at, size.0, None, true);
            }
        }
    }

    /// Stores a solved box, applying `position: relative` offsets.
    fn place(&mut self, n: NodeId, origin: NodeId, at: (f64, f64), size: (f64, f64), cb: (f64, Option<f64>)) {
        let (dx, dy) = self.relative_offset(n, cb);
        self.rel[n] = Some(Rel { origin, x: at.0 + dx, y: at.1 + dy, w: size.0, h: size.1, cbw: cb.0 });
    }

    fn relative_offset(&self, n: NodeId, cb: (f64, Option<f64>)) -> (f64, f64) {
        let Some(s) = self.style(n).filter(|s| s.position == Position::Relative) else {
            return (0.0, 0.0);
        };
        let get = |i: usize, basis: Option<f64>| match s.inset[i] {
            Dim::Len(l) => definite(l, basis),
            _ => None,
        };
        let dx = get(3, Some(cb.0)).or_else(|| get(1, Some(cb.0)).map(|v| -v));
        let dy = get(0, cb.1).or_else(|| get(2, cb.1).map(|v| -v));
        (dx.unwrap_or(0.0), dy.unwrap_or(0.0))
    }

    /// Converts a CSS size to a border-box size along one axis.
    fn to_border(&self, n: NodeId, v: f64, cbw: f64, vertical: bool) -> f64 {
        let e = self.edges(n, cbw);
        let extra = if vertical { e[0] + e[2] } else { e[1] + e[3] };
        if self.style(n).is_some_and(|s| s.border_box) { v.max(extra) } else { v.max(0.0) + extra }
    }

    fn width_dim(&mut self, n: NodeId, d: Dim, cbw: f64) -> Option<f64> {
        match d {
            Dim::Auto => None,
            Dim::Len(l) => Some(self.to_border(n, l.resolve(cbw), cbw, false)),
            Dim::MinContent => Some(self.content_widths(n).0),
            Dim::MaxContent => Some(self.content_widths(n).1),
            Dim::FitContent => Some(self.fit(n, cbw)),
        }
    }

    fn fit(&mut self, n: NodeId, cbw: f64) -> f64 {
        let (m, _) = self.margins(n, cbw);
        let (min, max) = self.content_widths(n);
        (cbw - m[1] - m[3]).min(max).max(min)
    }

    fn clamp_w(&mut self, n: NodeId, w: f64, cbw: f64) -> f64 {
        let Some(s) = self.style(n) else { return w };
        let max = self.width_dim(n, s.max_width, cbw).unwrap_or(f64::INFINITY);
        let min = self.width_dim(n, s.min_width, cbw).unwrap_or(0.0);
        w.min(max).max(min)
    }

    fn height_dim(&self, n: NodeId, d: Dim, cbw: f64, cbh: Option<f64>) -> Option<f64> {
        match d {
            Dim::Len(l) => definite(l, cbh).map(|v| self.to_border(n, v, cbw, true)),
            _ => None,
        }
    }

    fn clamp_h(&self, n: NodeId, h: f64, cbw: f64, cbh: Option<f64>) -> f64 {
        let Some(s) = self.style(n) else { return h };
        let max = self.height_dim(n, s.max_height, cbw, cbh).unwrap_or(f64::INFINITY);
        let min = self.height_dim(n, s.min_height, cbw, cbh).unwrap_or(0.0);
        h.min(max).max(min)
    }

    /// Aspect ratio applied to the box selected by `box-sizing`.
    fn ratio_height(&self, n: NodeId, w: f64, ratio: f64, cbw: f64) -> f64 {
        let e = self.edges(n, cbw);
        if self.style(n).is_some_and(|s| s.border_box && s.aspect_ratio.is_some()) {
            w / ratio
        } else {
            (w - e[1] - e[3]).max(0.0) / ratio + e[0] + e[2]
        }
    }

    fn ratio_width(&self, n: NodeId, h: f64, ratio: f64, cbw: f64) -> f64 {
        let e = self.edges(n, cbw);
        if self.style(n).is_some_and(|s| s.border_box && s.aspect_ratio.is_some()) {
            h * ratio
        } else {
            (h - e[0] - e[2]).max(0.0) * ratio + e[1] + e[3]
        }
    }

    fn ratio(&self, n: NodeId) -> Option<f64> {
        self.style(n)
            .and_then(|s| s.aspect_ratio)
            .or_else(|| self.natural_size(n).map(|(w, h)| w / h))
            .filter(|r| r.is_finite() && *r > 0.0)
    }

    /// Border-box height known without solving content, for a box of border-box width `w`.
    fn definite_height(&self, n: NodeId, w: f64, cbw: f64, cbh: Option<f64>) -> Option<f64> {
        let s = self.style(n)?;
        if let Some(h) = self.height_dim(n, s.height, cbw, cbh) {
            return Some(h);
        }
        let hint = if s.raw.contains_key("height") { None } else { self.attr_height(n) };
        if let Some(h) = hint {
            return Some(self.to_border(n, h, cbw, true));
        }
        if let Some(r) = self.ratio(n) {
            return Some(self.ratio_height(n, w, r, cbw));
        }
        self.natural_size(n).map(|(_, h)| {
            let e = self.edges(n, cbw);
            h + e[0] + e[2]
        })
    }

    fn attr_height(&self, n: NodeId) -> Option<f64> {
        matches!(self.tag(n), "img" | "video" | "canvas" | "svg" | "iframe")
            .then(|| self.attr_px(n, "height"))
            .flatten()
    }

    /// Clamped border-box width; `stretch` fills the containing block when `width` is auto.
    fn used_width(&mut self, n: NodeId, cbw: f64, cbh: Option<f64>, stretch: bool) -> f64 {
        let Some(s) = self.style(n) else { return 0.0 };
        let w = if let Some(w) = self.width_dim(n, s.width, cbw) {
            w
        } else if let Some(w) = self.preferred_width(n, cbw, cbh) {
            w
        } else if stretch {
            let (m, _) = self.margins(n, cbw);
            (cbw - m[1] - m[3]).max(0.0)
        } else {
            self.fit(n, cbw)
        };
        self.clamp_w(n, w, cbw)
    }

    /// Auto width dictated by a definite height and aspect ratio, or by replaced content.
    fn preferred_width(&self, n: NodeId, cbw: f64, cbh: Option<f64>) -> Option<f64> {
        let s = self.style(n)?;
        let e = self.edges(n, cbw);
        let natural = self.natural_size(n);
        if natural.is_some()
            && !s.raw.contains_key("width")
            && matches!(self.tag(n), "img" | "video" | "canvas" | "svg" | "iframe")
            && let Some(w) = self.attr_px(n, "width")
        {
            return Some(self.to_border(n, w, cbw, false));
        }
        if let Some(r) = self.ratio(n) {
            if let Some(h) = self.height_dim(n, s.height, cbw, cbh) {
                return Some(self.ratio_width(n, self.clamp_h(n, h, cbw, cbh), r, cbw));
            }
            if let Some((w, _)) = natural {
                let h = self.ratio_height(n, w + e[1] + e[3], r, cbw);
                let clamped = self.clamp_h(n, h, cbw, cbh);
                if (clamped - h).abs() > EPS {
                    return Some(self.ratio_width(n, clamped, r, cbw));
                }
            }
        }
        natural.map(|(w, _)| w + e[1] + e[3])
    }

    /// Min- and max-content border-box widths.
    fn content_widths(&mut self, n: NodeId) -> (f64, f64) {
        if let Some(known) = self.widths[n] {
            return known;
        }
        let Some(s) = self.style(n) else { return (0.0, 0.0) };
        if self.depth >= MAX_DEPTH {
            return (0.0, 0.0);
        }
        self.depth += 1;
        let fixed = match s.width {
            Dim::Len(l) if l.pct == 0.0 => Some(self.to_border(n, l.px, 0.0, false)),
            _ => self.preferred_width(n, 0.0, None),
        };
        let (min, max) = if let Some(w) = fixed {
            let compressible = self.is_replaced(n)
                && [s.width, s.max_width].iter().any(|d| matches!(d, Dim::Len(l) if l.pct != 0.0));
            (if compressible { 0.0 } else { w }, w)
        } else {
            let e = self.edges(n, 0.0);
            let extra = e[1] + e[3];
            let (min, max) = self.inner_widths(n, s);
            match s.width {
                Dim::MinContent => (min + extra, min + extra),
                Dim::MaxContent => (max + extra, max + extra),
                _ => (min + extra, max + extra),
            }
        };
        let limit = |solver: &Self, d: Dim| match d {
            Dim::Len(l) if l.pct == 0.0 => Some(solver.to_border(n, l.px, 0.0, false)),
            _ => None,
        };
        let hi = limit(self, s.max_width).unwrap_or(f64::INFINITY);
        let lo = limit(self, s.min_width).unwrap_or(0.0);
        self.depth -= 1;
        let result = (min.min(hi).max(lo), max.min(hi).max(lo));
        self.widths[n] = Some(result);
        result
    }

    fn inner_widths(&mut self, n: NodeId, s: &ComputedStyle) -> (f64, f64) {
        match s.display {
            Display::Flex | Display::InlineFlex => {
                let (kids, _) = self.items(n);
                let row = matches!(s.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
                let gaps = s.gap[1].px * kids.len().saturating_sub(1) as f64;
                let (mut min, mut max) = (0.0_f64, 0.0_f64);
                for kid in &kids {
                    let (lo, hi) = self.outer_widths(n, kid);
                    if row {
                        max += hi;
                        min = if s.flex_wrap == FlexWrap::NoWrap { min + lo } else { min.max(lo) };
                    } else {
                        min = min.max(lo);
                        max = max.max(hi);
                    }
                }
                if row {
                    max += gaps;
                    if s.flex_wrap == FlexWrap::NoWrap {
                        min += gaps;
                    }
                }
                (min, max.max(min))
            }
            Display::Grid | Display::InlineGrid => {
                let (kids, _) = self.items(n);
                let (items, cols, _) = self.place_grid(s, kids, 0.0);
                let gaps = s.gap[1].px * cols.saturating_sub(1) as f64;
                let min: f64 = self.grid_columns(n, s, &items, cols, Space::Min).iter().sum();
                let max: f64 = self.grid_columns(n, s, &items, cols, Space::Max).iter().sum();
                (min + gaps, max.max(min) + gaps)
            }
            _ => {
                let (mut min, mut max) = (0.0_f64, 0.0_f64);
                for kid in self.block_runs(n) {
                    let (lo, hi) = self.outer_widths(n, &kid);
                    min = min.max(lo);
                    max = max.max(hi);
                }
                (min, max)
            }
        }
    }

    fn outer_widths(&mut self, parent: NodeId, kid: &Kid) -> (f64, f64) {
        let (m, _) = self.kid_margins(kid, 0.0);
        let (min, max) = self.kid_widths(parent, kid);
        (min + m[1] + m[3], max + m[1] + m[3])
    }

    /// Solves with the height resolved from style (or `h` when given) and min/max applied.
    fn sized(&mut self, n: NodeId, w: f64, h: Option<f64>, cb: (f64, Option<f64>), fin: bool) -> Solved {
        let known = h.or_else(|| self.definite_height(n, w, cb.0, cb.1).map(|h| self.clamp_h(n, h, cb.0, cb.1)));
        let height = known.unwrap_or_else(|| {
            let natural = self.solve(n, w, None, cb.0, false).h;
            self.clamp_h(n, natural, cb.0, cb.1)
        });
        let indefinite = known.is_none() && self.solve(n, w, None, cb.0, false).h == height;
        self.solve(n, w, if indefinite { None } else { Some(height) }, cb.0, fin)
    }

    /// Solves the content of `n` for a border-box width and optional definite border-box height.
    fn solve(&mut self, n: NodeId, w: f64, h: Option<f64>, cbw: f64, fin: bool) -> Solved {
        let key = (n, w.to_bits(), h.unwrap_or(-1.0).to_bits(), cbw.to_bits());
        if !fin && let Some(known) = self.measured.get(&key) {
            return *known;
        }
        let e = self.edges(n, cbw);
        let empty = Solved { h: h.unwrap_or(e[0] + e[2]), ..Solved::default() };
        let Some(s) = self.style(n) else { return empty };
        if self.depth >= MAX_DEPTH || self.is_replaced(n) {
            return empty;
        }
        self.depth += 1;
        let cw = (w - e[1] - e[3]).max(0.0);
        let ch = h.map(|h| (h - e[0] - e[2]).max(0.0));
        let at = (e[3], e[0]);
        let mut solved = match s.display {
            Display::Flex | Display::InlineFlex => self.flex(n, s, at, cw, ch, fin),
            Display::Grid | Display::InlineGrid => self.grid(n, s, at, cw, ch, fin),
            _ => self.block(n, at, cw, ch, fin),
        };
        solved.h = h.unwrap_or(solved.h + e[0] + e[2]);
        if fin {
            self.solve_pending(n, w, solved.h, cbw);
        } else {
            self.measured.insert(key, solved);
        }
        self.depth -= 1;
        solved
    }

    fn solve_pending(&mut self, n: NodeId, w: f64, h: f64, cbw: f64) {
        while let Some(index) = self.pending.iter().position(|p| p.containing == n) {
            let p = self.pending.remove(index);
            self.absolute(p, w, h, cbw);
        }
    }

    fn absolute(&mut self, p: Pending, w: f64, h: f64, parent_cbw: f64) {
        let n = p.node;
        let cb = p.containing;
        let (Some(s), Some(cs)) = (self.style(n), self.style(cb)) else { return };
        let _ = parent_cbw;
        let b = cs.border_width;
        let cbw = (w - b[1] - b[3]).max(0.0);
        let cbh = (h - b[0] - b[2]).max(0.0);
        let mut fixed_at = p.at;
        let mut at = p.origin;
        while at != cb {
            let Some(r) = self.rel[at] else { break };
            fixed_at[0] += r.x;
            fixed_at[1] += r.y;
            if r.origin == at {
                break;
            }
            at = r.origin;
        }
        let get = |i: usize, basis: f64| match s.inset[i] {
            Dim::Len(l) => Some(l.resolve(basis)),
            _ => None,
        };
        let (top, right, bottom, left) = (get(0, cbh), get(1, cbw), get(2, cbh), get(3, cbw));
        let (mut m, auto) = self.margins(n, cbw);
        let replaced = self.is_replaced(n);
        let ratio = self.ratio(n);

        let mut bw = if s.width == Dim::Auto && !replaced {
            let stretched_h = match (top, bottom) {
                (Some(t), Some(b)) if s.height == Dim::Auto => Some((cbh - t - b - m[0] - m[2]).max(0.0)),
                _ => self.height_dim(n, s.height, cbw, Some(cbh)),
            };
            match (left, right, ratio.zip(stretched_h)) {
                (Some(l), Some(r), _) => (cbw - l - r - m[1] - m[3]).max(0.0),
                (_, _, Some((ratio, height))) => self.ratio_width(n, height, ratio, cbw),
                _ => {
                    let avail = cbw - left.unwrap_or(0.0) - right.unwrap_or(0.0) - m[1] - m[3];
                    let (min, max) = self.content_widths(n);
                    avail.min(max).max(min)
                }
            }
        } else {
            self.used_width(n, cbw, Some(cbh), false)
        };
        bw = self.clamp_w(n, bw, cbw);
        let stretched = match (top, bottom) {
            (Some(t), Some(b)) if s.height == Dim::Auto && !replaced && ratio.is_none() => {
                Some(self.clamp_h(n, (cbh - t - b - m[0] - m[2]).max(0.0), cbw, Some(cbh)))
            }
            _ => None,
        };
        let bh = self.sized(n, bw, stretched, (cbw, Some(cbh)), true).h;

        center_auto_margins(&mut m, &auto, (3, 1), left, right, cbw - bw);
        center_auto_margins(&mut m, &auto, (0, 2), top, bottom, cbh - bh);
        let x = match (left, right) {
            (Some(l), _) => b[3] + l + m[3],
            (None, Some(r)) => b[3] + cbw - r - m[1] - bw,
            _ => fixed_at[0] - p.align[0] * (bw + m[1] + m[3]) + m[3],
        };
        let y = match (top, bottom) {
            (Some(t), _) => b[0] + t + m[0],
            (None, Some(v)) => b[0] + cbh - v - m[2] - bh,
            _ => fixed_at[1] - p.align[1] * (bh + m[0] + m[2]) + m[0],
        };
        self.rel[n] = Some(Rel { origin: cb, x, y, w: bw, h: bh, cbw });
    }

    // ---- block flow ----

    fn is_inline_level(&self, n: NodeId) -> bool {
        matches!(self.dom.nodes[n].kind, NodeKind::Text(_))
            || self.style(n).is_some_and(|s| {
                matches!(
                    s.display,
                    Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid
                )
            })
    }

    /// Block children and anonymous runs of inline content; out-of-flow boxes join the open run.
    fn block_runs(&self, n: NodeId) -> Vec<Kid> {
        let mut out: Vec<Kid> = Vec::new();
        for c in self.flat_children(n) {
            if self.is_inline_level(c) || self.is_out_of_flow(c) {
                if let Some(Kid::Anon(run)) = out.last_mut() {
                    run.push(c);
                } else {
                    out.push(Kid::Anon(vec![c]));
                }
            } else {
                out.push(Kid::Elem(c));
            }
        }
        out
    }

    fn is_blank_run(&self, run: &[NodeId]) -> bool {
        run.iter().all(|&c| match &self.dom.nodes[c].kind {
            NodeKind::Text(t) => {
                t.trim().is_empty()
                    && self.dom.nodes[c].parent.and_then(|p| self.style(p)).is_none_or(|s| {
                        !matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap)
                    })
            }
            _ => self.is_out_of_flow(c),
        })
    }

    /// Whether the vertical margins of `n` may collapse with those of its children.
    fn collapses(&self, n: NodeId) -> bool {
        let Some(s) = self.style(n) else { return false };
        n != self.stage
            && s.display == Display::Block
            && !s.overflow_hidden
            && !self.is_out_of_flow(n)
            && !self.is_replaced(n)
            && s.raw.get("display").is_none_or(|d| d != "flow-root")
            && self.dom.nodes[n].parent.and_then(|p| self.style(p)).is_none_or(|p| {
                matches!(p.display, Display::Block | Display::InlineBlock | Display::Contents | Display::Inline)
            })
    }

    /// Margin of `n` after collapsing with its first (`last == false`) or last children.
    fn collapsed_margin(&self, n: NodeId, last: bool, cbw: f64) -> f64 {
        let index = if last { 2 } else { 0 };
        let mut margin = self.margins(n, cbw).0[index];
        let mut at = n;
        for _ in 0..MAX_DEPTH {
            let Some(child) = self.collapsing_child(at, last, cbw) else { break };
            margin = collapse(margin, self.margins(child, cbw).0[index]);
            at = child;
        }
        margin
    }

    fn collapsing_child(&self, n: NodeId, last: bool, cbw: f64) -> Option<NodeId> {
        let s = self.style(n)?;
        if !self.collapses(n) || self.edges(n, cbw)[if last { 2 } else { 0 }] != 0.0 {
            return None;
        }
        if last && (s.height != Dim::Auto || side(s.min_height, 0.0) != 0.0) {
            return None;
        }
        let runs = self.block_runs(n);
        let visible = |kid: &&Kid| match kid {
            Kid::Elem(_) => true,
            Kid::Anon(run) => !self.is_blank_run(run),
        };
        let kid = if last { runs.iter().rev().find(visible) } else { runs.iter().find(visible) };
        match kid {
            Some(Kid::Elem(c)) => Some(*c),
            _ => None,
        }
    }

    fn block(&mut self, n: NodeId, at: (f64, f64), cw: f64, ch: Option<f64>, fin: bool) -> Solved {
        let runs = self.block_runs(n);
        let top_child = self.collapsing_child(n, false, cw);
        let bottom_child = self.collapsing_child(n, true, cw);
        let mut y = 0.0;
        let mut margin = 0.0;
        let mut out = Solved::default();
        for kid in &runs {
            match kid {
                Kid::Anon(run) => {
                    let blank = self.is_blank_run(run);
                    if !blank {
                        y += margin;
                        margin = 0.0;
                    }
                    let offset = if blank { margin } else { 0.0 };
                    let solved = self.inline(n, run, (at.0, at.1 + y + offset), cw, ch, fin);
                    if !blank {
                        y += solved.h;
                        out.first_baseline = out.first_baseline.or(solved.first_baseline);
                        out.last_baseline = solved.last_baseline.or(out.last_baseline);
                    }
                }
                Kid::Elem(c) => {
                    let c = *c;
                    let (mut m, auto) = self.margins(c, cw);
                    let w = self.used_width(c, cw, ch, true);
                    let free = (cw - w - m[1] - m[3]).max(0.0);
                    match (auto[3], auto[1]) {
                        (true, true) => m[3] = free / 2.0,
                        (true, false) => m[3] = free,
                        _ => {}
                    }
                    let mut top = self.collapsed_margin(c, false, cw);
                    if top_child == Some(c) {
                        top = 0.0;
                    }
                    let solved = self.sized(c, w, None, (cw, ch), fin);
                    margin = collapse(margin, top);
                    let bottom = if bottom_child == Some(c) { 0.0 } else { self.collapsed_margin(c, true, cw) };
                    let child_y = at.1 + y + margin;
                    if solved.h > 0.0 {
                        y += margin + solved.h;
                        margin = bottom;
                    } else {
                        margin = collapse(margin, bottom);
                    }
                    if fin {
                        self.place(c, n, (at.0 + m[3], child_y), (w, solved.h), (cw, ch));
                    }
                    out.first_baseline = out.first_baseline.or(solved.first_baseline.map(|b| b + child_y));
                    out.last_baseline = solved.last_baseline.map(|b| b + child_y).or(out.last_baseline);
                }
            }
        }
        out.h = (y + margin).max(0.0);
        out
    }

    fn toks(&mut self, n: NodeId, nodes: &[NodeId], out: &mut Vec<Tok>, depth: usize) {
        for &c in nodes {
            if let NodeKind::Text(t) = &self.dom.nodes[c].kind {
                let owner = self.dom.nodes[c].parent.unwrap_or(n);
                let Some(s) = self.style(owner) else { continue };
                let keep = matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
                let lines = keep || s.white_space == WhiteSpace::PreLine;
                let wrap = !matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::NoWrap);
                let text = transform_text(t, s);
                let blank = measure_text(" ", s) + s.letter_spacing;
                let mut word = String::new();
                for ch in text.chars().chain(['\0']) {
                    let space = matches!(ch, ' ' | '\n' | '\t' | '\r' | '\0');
                    if !space {
                        word.push(ch);
                        continue;
                    }
                    if !word.is_empty() {
                        let w = measure_text(&word, s) + s.letter_spacing;
                        out.push(Tok::Word { owner, text: std::mem::take(&mut word), w });
                    }
                    if ch == '\n' && lines {
                        out.push(Tok::Newline);
                    } else if ch != '\0' && (keep || !matches!(out.last(), None | Some(Tok::Blank { .. } | Tok::Newline))) {
                        out.push(Tok::Blank { owner, w: blank, breakable: wrap, preserved: keep });
                    }
                }
            } else if self.is_out_of_flow(c) {
                out.push(Tok::OutOfFlow(c));
            } else if self.style(c).is_some_and(|s| s.float_right) {
                out.push(Tok::FloatRight(c));
            } else if self.tag(c) == "br" {
                out.push(Tok::Newline);
            } else if self.style(c).is_some_and(|s| s.display == Display::Inline) && !self.is_replaced(c) {
                if depth < MAX_DEPTH {
                    let (m, _) = self.margins(c, 0.0);
                    let e = self.edges(c, 0.0);
                    out.push(Tok::Open(c, m[3] + e[3]));
                    let kids = self.flat_children(c);
                    self.toks(n, &kids, out, depth + 1);
                    out.push(Tok::Close(m[1] + e[1]));
                }
            } else {
                let (min, max) = self.outer_widths(n, &Kid::Elem(c));
                out.push(Tok::Atom { node: c, w: max, min, max });
            }
        }
    }

    fn inline_widths(&mut self, n: NodeId, nodes: &[NodeId]) -> (f64, f64) {
        let mut toks = Vec::new();
        self.toks(n, nodes, &mut toks, 0);
        while matches!(toks.last(), Some(Tok::Blank { preserved: false, .. })) {
            toks.pop();
        }
        let (mut min, mut max, mut chunk, mut line) = (0.0_f64, 0.0_f64, 0.0, 0.0);
        for t in &toks {
            match t {
                Tok::Word { w, .. } | Tok::Open(_, w) | Tok::Close(w) => {
                    chunk += w;
                    line += w;
                }
                Tok::Blank { w, breakable, .. } => {
                    line += w;
                    chunk = if *breakable { 0.0 } else { chunk + w };
                }
                Tok::Atom { min: lo, max: hi, .. } => {
                    min = min.max(*lo);
                    line += hi;
                    chunk = 0.0;
                }
                _ => {
                    line = 0.0;
                    chunk = 0.0;
                }
            }
            min = min.max(chunk);
            max = max.max(line);
        }
        (min, max.max(min))
    }

    fn inline(&mut self, n: NodeId, nodes: &[NodeId], at: (f64, f64), w: f64, ch: Option<f64>, fin: bool) -> Solved {
        let mut toks = Vec::new();
        self.toks(n, nodes, &mut toks, 0);
        let Some(s) = self.style(n) else { return Solved::default() };
        let allow_wrap = !matches!(s.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre);
        let mut out = Solved::default();
        let mut start = 0;
        let mut spans: Vec<(NodeId, [f64; 4])> = Vec::new();
        let mut open: Vec<NodeId> = Vec::new();
        while start < toks.len() {
            let (mut x, mut end, mut stop) = (0.0, start, None);
            while end < toks.len() {
                match &toks[end] {
                    Tok::Newline => {
                        end += 1;
                        break;
                    }
                    Tok::Blank { w: b, breakable, .. } => {
                        x += b;
                        if *breakable {
                            stop = Some(end + 1);
                        }
                    }
                    Tok::Word { w: b, .. } | Tok::Atom { w: b, .. } => {
                        if allow_wrap && matches!(toks[end], Tok::Atom { .. }) && end > start {
                            stop = Some(end);
                        }
                        if allow_wrap && x + b > w + EPS && let Some(i) = stop.filter(|i| *i > start) {
                            end = i;
                            break;
                        }
                        x += b;
                    }
                    Tok::Open(_, b) | Tok::Close(b) => x += b,
                    _ => {}
                }
                end += 1;
            }
            let line = &toks[start..end];
            start = end;
            let last = line.iter().rposition(|t| t.is_content() && !matches!(t, Tok::Newline)).map_or(0, |i| i + 1);
            let (a, d) = font_metrics(s);
            let (mut above, mut below) = ((s.line_height + a - d) / 2.0, (s.line_height - a + d) / 2.0);
            let mut pieces: Vec<Piece> = Vec::new();
            let mut x = 0.0;
            for (i, t) in line.iter().enumerate() {
                match t {
                    Tok::Word { owner, text, w, .. } => {
                        if let Some(o) = self.style(*owner) {
                            let (a, d) = font_metrics(o);
                            above = above.max((o.line_height + a - d) / 2.0);
                            below = below.max((o.line_height - a + d) / 2.0);
                        }
                        match pieces.last_mut() {
                            Some(Piece::Text { owner: p, text: t, w: pw, x: px }) if p == owner && (*px + *pw - x).abs() < EPS => {
                                t.push_str(text);
                                *pw += w;
                            }
                            _ => pieces.push(Piece::Text { owner: *owner, text: text.clone(), x, w: *w }),
                        }
                        x += w;
                    }
                    Tok::Blank { owner, w, preserved, .. } if i < last && (x > 0.0 || *preserved) => {
                        if let Some(Piece::Text { owner: p, text, w: pw, .. }) = pieces.last_mut() && p == owner {
                            text.push(' ');
                            *pw += w;
                        }
                        x += w;
                    }
                    Tok::Atom { node, w: outer, .. } => {
                        let (m, _) = self.margins(*node, w);
                        let bw = self.used_width(*node, w, ch, false);
                        let solved = self.sized(*node, bw, None, (w, ch), fin);
                        let base = solved.last_baseline.unwrap_or(solved.h + m[2]);
                        above = above.max(base + m[0]);
                        below = below.max(solved.h + m[2] - base);
                        pieces.push(Piece::Atom { node: *node, x, solved, size: (bw, solved.h), margin: m });
                        x += outer.min(bw + m[1] + m[3]);
                    }
                    Tok::Open(_, b) | Tok::Close(b) => x += b,
                    _ => {}
                }
            }
            if !line.iter().any(Tok::is_content) {
                above = 0.0;
                below = 0.0;
            }
            let shift = at.0 + match s.text_align {
                TextAlignCss::Center => (w - x) / 2.0,
                TextAlignCss::Right => w - x,
                _ => 0.0,
            };
            let baseline = at.1 + out.h + above;
            if fin {
                let mut right_edge = at.0 + w;
                for t in line {
                    match t {
                        Tok::Open(c, _) => open.push(*c),
                        Tok::OutOfFlow(c) => self.defer(*c, n, [at.0, at.1 + out.h], [0.0; 2]),
                        Tok::FloatRight(c) => {
                            let (m, _) = self.margins(*c, w);
                            let (_, max_w) = self.content_widths(*c);
                            let fw = self.used_width(*c, w, ch, false).min(max_w.max(1.0));
                            let solved = self.sized(*c, fw, None, (w, ch), true);
                            let fx = right_edge - m[1] - fw;
                            let fy = at.1 + out.h + m[0];
                            self.place(*c, n, (fx, fy), (fw, solved.h), (w, ch));
                            right_edge = (fx - m[3]).max(at.0);
                        }
                        _ => {}
                    }
                }
                for p in pieces {
                    match p {
                        Piece::Text { owner, text, x, w } => {
                            let Some(o) = self.style(owner) else { continue };
                            let (a, d) = font_metrics(o);
                            let r = [x + shift, baseline - a, x + shift + w, baseline + d];
                            let mut up = Some(owner);
                            while let Some(c) = up.filter(|c| *c != n && open.contains(c)) {
                                spans.push((c, r));
                                up = self.dom.nodes[c].parent;
                            }
                            let width = measure_text(&text, o);
                            self.lines.push((owner, n, TextLine { text, x: x + shift, baseline, width }));
                        }
                        Piece::Atom { node, x, solved, size, margin } => {
                            let base = solved.last_baseline.unwrap_or(solved.h + margin[2]);
                            let va = self
                                .style(node)
                                .and_then(|st| {
                                    let raw = st.raw.get("vertical-align")?.trim();
                                    let ctx = super::values::UnitCtx { font_size: st.font_size, ..Default::default() };
                                    super::values::parse_len(raw, &ctx).map(|l| l.resolve(st.line_height))
                                })
                                .unwrap_or(0.0);
                            self.place(node, n, (x + shift + margin[3], baseline - base - va), size, (w, ch));
                        }
                    }
                }
            }
            out.first_baseline = out.first_baseline.or(Some(baseline));
            out.last_baseline = Some(baseline);
            out.h += above + below;
        }
        for (c, r) in spans {
            let e = self.edges(c, w);
            let (x, y, r2, b) = (r[0] - e[3], r[1] - e[0], r[2] + e[1], r[3] + e[2]);
            let old = self.rel[c].map_or([x, y, r2, b], |o| [o.x.min(x), o.y.min(y), (o.x + o.w).max(r2), (o.y + o.h).max(b)]);
            self.rel[c] = Some(Rel { origin: n, x: old[0], y: old[1], w: old[2] - old[0], h: old[3] - old[1], cbw: w });
        }
        out
    }

    fn flex(&mut self, n: NodeId, s: &ComputedStyle, at: (f64, f64), cw: f64, ch: Option<f64>, fin: bool) -> Solved {
        let row = matches!(s.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        let reverse = matches!(s.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
        let (kids, abs) = self.items(n);
        let main = if row { Some(cw) } else { ch };
        let gap = s.gap[usize::from(row)].resolve(main.unwrap_or(0.0));
        let cross_gap = s.gap[usize::from(!row)].resolve(0.0);
        let (ms, me, cs, ce) = if row { (3, 1, 0, 2) } else { (0, 2, 3, 1) };
        let mut lines: Vec<Vec<FlexItem>> = vec![Vec::new()];
        let mut used = 0.0;
        for kid in kids {
            let (margin, auto) = self.kid_margins(&kid, cw);
            let ks = self.kid_style(&kid);
            let align = pick(ks.map_or(Align::Normal, |k| k.align_self), pick(s.align_items, Align::Stretch));
            let (lo, hi) = self.kid_widths(n, &kid);
            let mut width = hi;
            if let Kid::Elem(c) = kid {
                width = if row { self.used_width(c, cw, ch, false).max(if ks.is_some_and(|k| k.width == Dim::Auto) { hi } else { 0.0 }) }
                    else { self.used_width(c, cw, ch, align == Align::Stretch && !auto[1] && !auto[3]) };
            } else if !row { width = if align == Align::Stretch { cw } else { hi.min(cw).max(lo) }; }
            let mut base = if row { width } else { self.solve_kid(n, &kid, width, None, (cw, ch)).h };
            let mut min = if ks.is_some_and(|k| k.overflow_hidden) { 0.0 } else if row { lo.min(width) } else { base };
            let mut max = f64::INFINITY;
            if let (Kid::Elem(c), Some(k)) = (&kid, ks) {
                if let Dim::Len(l) = k.flex_basis && let Some(v) = definite(l, main) { base = self.to_border(*c, v, cw, !row); }
                if row { max = self.clamp_w(*c, f64::MAX, cw); min = self.clamp_w(*c, min, cw); }
                else { max = self.clamp_h(*c, f64::MAX, cw, ch); min = self.clamp_h(*c, min, cw, ch); }
            }
            let hypo = base.min(max).max(min);
            let outer = hypo + margin[ms] + margin[me];
            if s.flex_wrap != FlexWrap::NoWrap && used > 0.0 && main.is_some_and(|m| used + outer > m + EPS) {
                lines.push(Vec::new());
                used = 0.0;
            }
            used += outer + gap;
            if let Some(line) = lines.last_mut() {
                line.push(FlexItem { kid, margin, auto, base, min, max, main: hypo, cross: width,
                    grow: ks.map_or(0.0, |k| k.flex_grow), shrink: ks.map_or(1.0, |k| k.flex_shrink), align });
            }
        }
        let mut sizes = Vec::new();
        let single = lines.len() == 1;
        for line in &mut lines {
            let gaps = gap * line.len().saturating_sub(1) as f64;
            if let Some(m) = main {
                let room = m - gaps - line.iter().map(|i| i.margin[ms] + i.margin[me]).sum::<f64>();
                let growing = line.iter().map(|i| i.main).sum::<f64>() < room;
                let mut frozen = vec![false; line.len()];
                for _ in 0..=line.len() {
                    let free = room - line.iter().zip(&frozen).map(|(i, f)| if *f { i.main } else { i.base }).sum::<f64>();
                    let factor = |i: &FlexItem| if growing { i.grow } else { i.shrink * i.base };
                    let total: f64 = line.iter().zip(&frozen).filter(|(_, f)| !**f).map(|(i, _)| factor(i)).sum();
                    if total <= 0.0 { break; }
                    let scale = if growing { total.max(1.0) } else { total };
                    let mut violation = 0.0;
                    let raw: Vec<f64> = line.iter().map(|i| i.base + free * factor(i) / scale).collect();
                    for ((i, f), r) in line.iter_mut().zip(&frozen).zip(&raw) {
                        if !*f { i.main = r.min(i.max).max(i.min); violation += i.main - r; }
                    }
                    if violation.abs() < EPS { break; }
                    for ((i, f), r) in line.iter().zip(&mut frozen).zip(&raw) {
                        if (violation > 0.0 && i.main > *r) || (violation < 0.0 && i.main < *r) { *f = true; }
                    }
                }
            }
            let mut size = 0.0_f64;
            for i in line.iter_mut() {
                if row { i.cross = self.solve_kid(n, &i.kid, i.main, None, (cw, ch)).h; }
                size = size.max(i.cross + i.margin[cs] + i.margin[ce]);
            }
            sizes.push(size);
        }
        let cross = if row { ch } else { Some(cw) };
        if single && s.flex_wrap == FlexWrap::NoWrap && let (Some(c), Some(z)) = (cross, sizes.first_mut()) { *z = c; }
        let total: f64 = sizes.iter().sum::<f64>() + cross_gap * sizes.len().saturating_sub(1) as f64;
        let free = cross.map_or(0.0, |c| c - total);
        let count = sizes.len();
        if matches!(s.align_content, Align::Normal | Align::Stretch) && free > 0.0 {
            for z in &mut sizes { *z += free / count as f64; }
        }
        let (mut pos, extra) = distribute(s.align_content, free, count);
        let mut longest = 0.0_f64;
        let mut out = Solved::default();
        for (line, size) in lines.iter().zip(&sizes) {
            let len = line.iter().map(|i| i.main + i.margin[ms] + i.margin[me]).sum::<f64>() + gap * line.len().saturating_sub(1) as f64;
            longest = longest.max(len);
            let extent = main.unwrap_or(len);
            let mut free = extent - len;
            let autos = line.iter().map(|i| usize::from(i.auto[ms]) + usize::from(i.auto[me])).sum::<usize>();
            let share = if autos > 0 { free.max(0.0) / autos as f64 } else { 0.0 };
            if autos > 0 { free = 0.0; }
            let (mut p, between) = distribute(s.justify_content, free, line.len());
            for i in line {
                p += i.margin[ms] + if i.auto[ms] { share } else { 0.0 };
                let room = size - i.margin[cs] - i.margin[ce];
                let mut z = i.cross;
                let has_auto = i.auto[cs] || i.auto[ce];
                if row && i.align == Align::Stretch && !has_auto && self.kid_style(&i.kid).is_none_or(|k| k.height == Dim::Auto) {
                    z = match i.kid { Kid::Elem(c) => self.clamp_h(c, room, cw, ch), Kid::Anon(_) => room };
                }
                let part = match (i.auto[cs], i.auto[ce]) { (true, true) => 0.5, (true, false) => 1.0, (false, true) => 0.0, _ => align_fraction(i.align) };
                let q = pos + i.margin[cs] + (room - z) * part;
                let m = if reverse { extent - p - i.main } else { p };
                let (xy, wh) = if row { ((at.0 + m, at.1 + q), (i.main, z)) } else { ((at.0 + q, at.1 + m), (z, i.main)) };
                let solved = self.solve_kid(n, &i.kid, wh.0, Some(wh.1), (cw, ch));
                out.first_baseline = out.first_baseline.or(solved.first_baseline.map(|b| b + xy.1));
                if fin { self.place_kid(n, &i.kid, xy, wh, (cw, ch)); }
                p += i.main + i.margin[me] + if i.auto[me] { share } else { 0.0 } + gap + between;
            }
            pos += size + cross_gap + extra;
        }
        out.last_baseline = out.first_baseline;
        out.h = if row { total } else { longest };
        if fin {
            let h = ch.unwrap_or(out.h);
            for c in abs {
                let a = align_fraction(pick(self.style(c).map_or(Align::Normal, |k| k.align_self), s.align_items));
                let j = align_fraction(s.justify_content);
                let (fx, fy) = if row { (j, a) } else { (a, j) };
                self.defer(c, n, [at.0 + cw * fx, at.1 + h * fy], [fx, fy]);
            }
        }
        out
    }

    fn place_grid(&self, s: &ComputedStyle, kids: Vec<Kid>, cbw: f64) -> (Vec<GridItem>, usize, usize) {
        let mut cols = s.grid_columns.len().max(1);
        let mut rows = s.grid_rows.len();
        let resolve = |p: GridPlacement, n: usize| {
            let line = |v: i32| if v < 0 { (n as i32 + 1 + v).max(0) } else { v.min(MAX_GRID_LINE) - 1 } as usize;
            let span = (p.span.max(1) as usize).min(MAX_GRID_SPAN);
            match (p.start, p.end) {
                (0, 0) => (None, span),
                (0, e) => (Some(line(e).saturating_sub(span)), span),
                (b, 0) => (Some(line(b)), span),
                (b, e) => (Some(line(b).min(line(e))), line(b).abs_diff(line(e)).clamp(1, MAX_GRID_SPAN)),
            }
        };
        let spots: Vec<_> = kids.iter().map(|k| self.kid_style(k).map_or(((None, 1), (None, 1)), |k| (resolve(k.grid_column, s.grid_columns.len()), resolve(k.grid_row, s.grid_rows.len())))).collect();
        for (c, _) in &spots { cols = cols.max(c.0.unwrap_or(0) + c.1); }
        let flow = s.grid_flow_column;
        if flow { rows = rows.max(1); cols = cols.max(1); }
        let mut taken: HashSet<(usize, usize)> = HashSet::new();
        let mut found = vec![(0, 0); kids.len()];
        for pass in 0..2 {
            for (i, (c, r)) in spots.iter().enumerate() {
                let fixed = c.0.is_some() && r.0.is_some();
                if fixed != (pass == 0) { continue; }
                let minor = if flow { rows.max(r.1) } else { cols };
                let mut k = 0;
                let spot = loop {
                    let (a, b) = (k / minor, k % minor);
                    let (y, x) = if flow { (b, a) } else { (a, b) };
                    k += 1;
                    let (x, y) = if fixed { (c.0.unwrap_or(0), r.0.unwrap_or(0)) } else { (x, y) };
                    let fits = c.0.is_none_or(|v| v == x) && r.0.is_none_or(|v| v == y) && if flow { y + r.1 <= minor } else { x + c.1 <= minor };
                    let clear = || (y..y + r.1).all(|y| (x..x + c.1).all(|x| !taken.contains(&(y, x))));
                    if fixed || (fits && clear()) || k > 200_000 { break (x, y); }
                };
                for y in spot.1..spot.1 + r.1 { for x in spot.0..spot.0 + c.1 { taken.insert((y, x)); } }
                rows = rows.max(spot.1 + r.1);
                cols = cols.max(spot.0 + c.1);
                found[i] = spot;
            }
        }
        let items = kids.into_iter().zip(spots).zip(found).map(|((kid, (c, r)), (x, y))| {
            let (margin, auto) = self.kid_margins(&kid, cbw);
            GridItem { kid, col: (x, c.1), row: (y, r.1), margin, auto }
        }).collect();
        (items, cols, rows)
    }

    fn grid_columns(&mut self, n: NodeId, s: &ComputedStyle, items: &[GridItem], cols: usize, space: Space) -> Vec<f64> {
        let list: Vec<Contribution> = items.iter().map(|i| {
            let (min, max) = self.outer_widths(n, &i.kid);
            Contribution { start: i.col.0, span: i.col.1, min, max }
        }).collect();
        size_tracks(&s.grid_columns, s.grid_auto_columns, cols, space, s.gap[1], &list, matches!(s.justify_content, Align::Normal | Align::Stretch))
    }

    fn grid(&mut self, n: NodeId, s: &ComputedStyle, at: (f64, f64), cw: f64, ch: Option<f64>, fin: bool) -> Solved {
        let (kids, abs) = self.items(n);
        let (items, cols, rows) = self.place_grid(s, kids, cw);
        let widths = self.grid_columns(n, s, &items, cols, Space::Definite(cw));
        let (xs, _) = offsets(&widths, s.gap[1].resolve(cw), s.justify_content, Some(cw));
        let mut list = Vec::new();
        let mut used = Vec::new();
        for i in &items {
            let area = span_size(&xs, &widths, i.col);
            let ks = self.kid_style(&i.kid);
            let justify = pick(ks.map_or(Align::Normal, |k| k.justify_self), pick(s.justify_items, Align::Stretch));
            let w = match i.kid {
                Kid::Elem(c) => self.used_width(c, area, None, justify == Align::Stretch && !i.auto[1] && !i.auto[3]),
                Kid::Anon(_) if justify == Align::Stretch => area,
                Kid::Anon(_) => {
                    let (min, max) = self.kid_widths(n, &i.kid);
                    max.min(area.max(min))
                }
            };
            let h = self.solve_kid(n, &i.kid, w, None, (area, None)).h + i.margin[0] + i.margin[2];
            list.push(Contribution { start: i.row.0, span: i.row.1, min: h, max: h });
            used.push((area, w, justify));
        }
        let heights = size_tracks(&s.grid_rows, s.grid_auto_rows, rows, ch.map_or(Space::Max, Space::Definite), s.gap[0], &list, matches!(s.align_content, Align::Normal | Align::Stretch));
        let (ys, total) = offsets(&heights, s.gap[0].resolve(ch.unwrap_or(0.0)), s.align_content, ch);
        if fin {
            for (i, (area, w, justify)) in items.iter().zip(used) {
                let tall = span_size(&ys, &heights, i.row);
                let ks = self.kid_style(&i.kid);
                let align = pick(ks.map_or(Align::Normal, |k| k.align_self), pick(s.align_items, Align::Stretch));
                let room = tall - i.margin[0] - i.margin[2];
                let stretch = align == Align::Stretch && !i.auto[0] && !i.auto[2] && ks.is_none_or(|k| k.height == Dim::Auto && k.aspect_ratio.is_none());
                let h = match i.kid { Kid::Elem(c) if stretch => self.clamp_h(c, room, area, Some(tall)), _ => self.solve_kid(n, &i.kid, w, None, (area, Some(tall))).h };
                let fx = if i.auto[3] { if i.auto[1] { 0.5 } else { 1.0 } } else { align_fraction(justify) };
                let fy = if i.auto[0] { if i.auto[2] { 0.5 } else { 1.0 } } else { align_fraction(align) };
                let x = at.0 + xs[i.col.0] + i.margin[3] + (area - i.margin[1] - i.margin[3] - w) * fx;
                let y = at.1 + ys[i.row.0] + i.margin[0] + (room - h) * fy;
                self.place_kid(n, &i.kid, (x, y), (w, h), (area, Some(tall)));
            }
            for c in abs {
                let own = self.style(c);
                let fx = align_fraction(pick(own.map_or(Align::Normal, |k| k.justify_self), s.justify_items));
                let fy = align_fraction(pick(own.map_or(Align::Normal, |k| k.align_self), s.align_items));
                self.defer(c, n, [at.0 + cw * fx, at.1 + ch.unwrap_or(total) * fy], [fx, fy]);
            }
        }
        Solved { h: total, ..Solved::default() }
    }
}

fn span_size(at: &[f64], sizes: &[f64], (start, span): (usize, usize)) -> f64 {
    let end = start + span - 1;
    at[end] + sizes[end] - at[start]
}

fn offsets(sizes: &[f64], gap: f64, align: Align, space: Option<f64>) -> (Vec<f64>, f64) {
    let total = sizes.iter().sum::<f64>() + gap * sizes.len().saturating_sub(1) as f64;
    let (mut p, extra) = distribute(align, space.map_or(0.0, |s| s - total), sizes.len());
    (sizes.iter().map(|s| { let at = p; p += s + gap + extra; at }).collect(), total)
}

fn size_tracks(tracks: &[TrackSize], auto: TrackSize, count: usize, space: Space, gap: LenPct, items: &[Contribution], stretch: bool) -> Vec<f64> {
    let basis = if let Space::Definite(v) = space { Some(v) } else { None };
    let track = |i: usize| tracks.get(i).copied().unwrap_or(auto);
    let mut size = vec![0.0_f64; count];
    let mut limit = vec![0.0_f64; count];
    for i in 0..count {
        if let TrackSize::Len(l) | TrackSize::MinMaxFr(l, _) | TrackSize::MinMaxLen(l, _) = track(i) { size[i] = l.resolve(basis.unwrap_or(0.0)); }
        limit[i] = if let TrackSize::MinMaxLen(_, l) = track(i) { l.resolve(basis.unwrap_or(0.0)) } else { size[i] };
    }
    for it in items {
        let flexible: Vec<usize> = (it.start..it.start + it.span).filter(|i| !matches!(track(*i), TrackSize::Len(_) | TrackSize::MinMaxFr(..) | TrackSize::MinMaxLen(..))).collect();
        let have: f64 = size[it.start..it.start + it.span].iter().sum();
        let top: f64 = limit[it.start..it.start + it.span].iter().sum();
        for &i in &flexible {
            let part = flexible.len() as f64;
            let lo = if track(i) == TrackSize::MaxContent { it.max } else { it.min };
            let hi = if track(i) == TrackSize::MinContent { it.min } else { it.max };
            size[i] += (lo - have).max(0.0) / part;
            limit[i] = (limit[i] + (hi - top).max(0.0) / part).max(size[i]);
        }
    }
    let Some(total) = basis else { return if space == Space::Min { size } else { limit } };
    let total = total - gap.resolve(total) * count.saturating_sub(1) as f64;
    let fr = |i: usize| match track(i) { TrackSize::Fr(f) | TrackSize::MinMaxFr(_, f) => f, _ => 0.0 };
    let want: f64 = (0..count).filter(|i| fr(*i) == 0.0).map(|i| limit[i] - size[i]).sum();
    let free = (total - size.iter().sum::<f64>()).max(0.0);
    if want > 0.0 { for i in 0..count { if fr(i) == 0.0 { size[i] += (limit[i] - size[i]) * (free / want).min(1.0); } } }
    let mut active: Vec<usize> = (0..count).filter(|i| fr(*i) > 0.0).collect();
    if active.is_empty() && stretch {
        let autos: Vec<usize> = (0..count).filter(|i| track(*i) == TrackSize::Auto).collect();
        let free = (total - size.iter().sum::<f64>()).max(0.0);
        for &i in &autos { size[i] += free / autos.len() as f64; }
    }
    while !active.is_empty() {
        let fixed: f64 = (0..count).filter(|i| !active.contains(i)).map(|i| size[i]).sum();
        let unit = (total - fixed).max(0.0) / active.iter().map(|i| fr(*i)).sum::<f64>().max(1.0);
        let before = active.len();
        active.retain(|i| size[*i] <= unit * fr(*i) + EPS);
        if active.len() == before { for &i in &active { size[i] = unit * fr(i); } break; }
    }
    size
}

fn center_auto_margins(m: &mut [f64; 4], auto: &[bool; 4], (a, b): (usize, usize), start: Option<f64>, end: Option<f64>, room: f64) {
    if let (Some(s), Some(e)) = (start, end) {
        let free = room - s - e - m[a] - m[b];
        match (auto[a], auto[b]) {
            (true, true) => m[a] = free.max(0.0) / 2.0,
            (true, false) => m[a] = free,
            _ => {}
        }
    }
}
