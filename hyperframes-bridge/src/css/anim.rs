//! CSS `@keyframes` + `animation:` -> canonical keyframe tracks.
use std::collections::BTreeMap;

use serde_json::Value;

use super::cascade::StyleMap;
use super::color::{format_color, parse_color};
use super::layout::LayoutTree;
use super::parser::Stylesheet;
use super::values::{UnitCtx, parse_len, parse_transform};
use super::{ComputedStyle, TransformParts};
use crate::anim::{TrackMap, canonical_property};
use crate::api::HfKeyframeSpec;
use crate::dom::Dom;
use crate::gsap::ease::Ease;

const MAX_KEYS: usize = 4000;

fn parts(t: &TransformParts) -> [(&'static str, f64); 12] {
    [("x", t.x), ("y", t.y), ("z", t.z), ("xPercent", t.x_percent), ("yPercent", t.y_percent), ("scaleX", t.scale_x), ("scaleY", t.scale_y), ("rotation", t.rotation), ("rotationX", t.rotation_x), ("rotationY", t.rotation_y), ("skewX", t.skew_x), ("skewY", t.skew_y)]
}

/// Converts one declaration into canonical `(property, value)` pairs.
fn convert(name: &str, value: &str, ctx: &UnitCtx, own: (f64, f64), parent: (f64, f64)) -> Vec<(String, Value)> {
    let value = value.trim();
    if name == "transform" {
        return parts(&parse_transform(value, ctx)).iter().map(|(n, v)| ((*n).to_string(), Value::from(*v))).collect();
    }
    let basis = match name {
        "width" | "left" | "right" | "max-width" | "min-width" => parent.0,
        "height" | "top" | "bottom" | "max-height" | "min-height" => parent.1,
        _ => own.0,
    };
    let v = match name {
        "opacity" => value.strip_suffix('%').map_or_else(|| value.parse().ok(), |p| p.parse::<f64>().ok().map(|v| v / 100.0)).map(Value::from),
        "visibility" => Some(Value::from(u8::from(value == "visible"))),
        "letter-spacing" if value == "normal" => Some(Value::from(0.0)),
        "filter" | "clip-path" | "box-shadow" | "text-shadow" => Some(Value::from(value)),
        "scale" | "translate" | "rotate" => return convert("transform", &format!("{name}({})", value.split_whitespace().collect::<Vec<_>>().join(",")), ctx, own, parent),
        _ => parse_color(value)
            .map(|c| Value::from(format_color(c)))
            .or_else(|| parse_len(value, ctx).map(|l| Value::from(l.resolve(basis))))
            .or_else(|| value.parse::<f64>().ok().map(Value::from))
            .or_else(|| (name != "background" && value != "auto").then(|| Value::from(value))),
    };
    v.map_or_else(Vec::new, |v| canonical_property(name).into_iter().map(|n| (n, v.clone())).collect())
}

type PropConverter<'a> = &'a dyn Fn(&str, &str) -> Vec<(String, Value)>;
type KeyframeTrack = (String, Vec<(f64, Value, Ease)>);

fn base_value(prop: &str, name: &str, style: &ComputedStyle, conv: PropConverter<'_>) -> Option<Value> {
    if let Some((_, v)) = parts(&style.transform).iter().find(|(n, _)| *n == prop) {
        return Some(Value::from(*v));
    }
    match name {
        "opacity" => Some(Value::from(style.opacity)),
        "color" => Some(Value::from(format_color(style.color))),
        "background-color" | "background" => Some(Value::from(format_color(style.background_color))),
        _ => style.raw.get(name).and_then(|v| conv(name, v).into_iter().find(|(n, _)| n == prop).map(|p| p.1)).or_else(|| match name {
            "filter" | "clip-path" | "box-shadow" | "text-shadow" => Some(Value::from("none")),
            "border-radius" | "letter-spacing" | "stroke-dashoffset" => Some(Value::from(0.0)),
            _ => None,
        }),
    }
}

/// CSS `steps(n)` means jump-end, unlike GSAP's.
fn timing(s: &str) -> Ease {
    let s = s.trim();
    let explicit = if s.starts_with("steps(") && !s.contains(',') { s.replace(')', ", end)") } else { s.to_string() };
    Ease::parse(if explicit.is_empty() { "ease" } else { &explicit }).unwrap_or(Ease::Linear)
}

/// `clip_start(node)` is the absolute start of the node's nearest timed clip; CSS animations begin there.
/// Iterations are unrolled up to `comp_duration`.
#[allow(clippy::too_many_arguments)]
pub fn compile_css_animations(
    dom: &Dom,
    styles: &StyleMap,
    layout: &LayoutTree,
    sheets: &[Stylesheet],
    clip_start: &dyn Fn(crate::dom::NodeId) -> f64,
    comp_duration: f64,
    viewport: (f64, f64),
) -> TrackMap {
    let mut out = TrackMap::new();
    for node in 0..dom.nodes.len() {
        let Some(style) = styles.get(node) else { continue };
        let size = |n| layout.get(n).map(|b| (b.rect.width, b.rect.height));
        let own = size(node).unwrap_or_default();
        let parent = dom.nodes.get(node).and_then(|n| n.parent).and_then(size).unwrap_or(viewport);
        let ctx = UnitCtx { font_size: style.font_size, viewport, current_color: style.color, ..UnitCtx::default() };
        let conv = |n: &str, v: &str| convert(n, v, &ctx, own, parent);
        for anim in &style.animations {
            let Some(rule) = sheets.iter().rev().flat_map(|s| s.keyframes.iter().rev()).find(|k| k.name == anim.name) else { continue };
            let clip = clip_start(node);
            let start = clip + anim.delay;
            let mut tracks: BTreeMap<String, KeyframeTrack> = BTreeMap::new();
            for (offset, decls) in &rule.frames {
                let ease = timing(decls.iter().rev().find(|d| d.name == "animation-timing-function").map_or(&anim.timing, |d| &d.value));
                for d in decls.iter().filter(|d| !d.name.starts_with("animation")) {
                    for (prop, v) in conv(&d.name, &d.value) {
                        let frames = &mut tracks.entry(prop).or_insert_with(|| (d.name.clone(), Vec::new())).1;
                        frames.retain(|f| f.0 != *offset);
                        frames.push((*offset, v, ease.clone()));
                    }
                }
            }
            for (prop, (name, mut frames)) in tracks {
                let base = base_value(&prop, &name, style, &conv);
                if let Some(b) = &base {
                    if frames.first().is_some_and(|f| f.0 > 0.0) {
                        frames.insert(0, (0.0, b.clone(), timing(&anim.timing)));
                    }
                    if frames.last().is_some_and(|f| f.0 < 1.0) {
                        frames.push((1.0, b.clone(), Ease::Linear));
                    }
                    if name == "transform" && frames.iter().all(|f| f.1 == *b) {
                        continue;
                    }
                }
                let dur = anim.duration.max(1e-6);
                let count = anim.iterations.min(((comp_duration - start) / dur).ceil().max(1.0)).min((MAX_KEYS / frames.len().max(1)) as f64);
                let mut keys: Vec<HfKeyframeSpec> = Vec::new();
                let mut push = |time: f64, value: &Value, easing: String| {
                    if keys.last().is_none_or(|k| k.time != time || k.value != *value) {
                        keys.push(HfKeyframeSpec { property: prop.clone(), time, value: value.clone(), easing });
                    }
                };
                if let Some(b) = base.as_ref().filter(|_| anim.delay > 0.0 && !matches!(anim.fill.as_str(), "backwards" | "both")) {
                    push(clip, b, String::new());
                }
                for it in 0..count.ceil() as usize {
                    let rev = match anim.direction.as_str() {
                        "reverse" => true,
                        "alternate" => it % 2 == 1,
                        "alternate-reverse" => it % 2 == 0,
                        _ => false,
                    };
                    let n = frames.len();
                    for i in 0..n {
                        let idx = if rev { n - 1 - i } else { i };
                        let Some((o, v, own_ease)) = frames.get(idx) else { continue };
                        let easing = match i {
                            0 => "hold".to_string(),
                            _ if rev => own_ease.reversed().to_css_or_gsap_string(),
                            _ => frames.get(idx.saturating_sub(1)).map_or_else(String::new, |f| f.2.to_css_or_gsap_string()),
                        };
                        push(start + dur * (it as f64 + if rev { 1.0 - o } else { *o }), v, easing);
                    }
                }
                if let Some(b) = base.as_ref().filter(|_| anim.iterations.is_finite() && !matches!(anim.fill.as_str(), "forwards" | "both")) {
                    push(start + dur * count, b, "hold".into());
                }
                let slot = out.entry((node, prop)).or_default();
                if let Some(t) = keys.first().map(|k| k.time) {
                    slot.retain(|k| k.time < t);
                }
                slot.extend(keys);
            }
        }
    }
    out
}
