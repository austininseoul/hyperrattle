//! `data-layer-style` -> AE layer styles; CSS shadows -> layer styles / effects.
//!
//! Normalised entries are objects with a kebab-case `type`, snake_case parameter names and either static
//! values or keyframe arrays (`[{"time": 0, "value": 10, "easing": "power2.out"}, ..]`).
use rattlefx_engine::model::{
    BevelStyle, BevelTechnique, BlendMode, GlowSource, GlowTechnique, GradientKind, GradientStop, LayerStyle, PropValue,
    Property, StrokePosition,
};
use serde_json::{Map, Value, json};

use super::masks::{blend_mode_slug, parse_blend_mode};
use crate::anim::apply_track;
use crate::api::HfKeyframeSpec;
use crate::css::color::{format_color, parse_color};
use crate::css::values::split_top_level;
use crate::css::{Rgba, Shadow};

const BLACK: Rgba = [0.0, 0.0, 0.0, 1.0];
const WHITE: Rgba = [1.0, 1.0, 1.0, 1.0];
const RED: Rgba = [1.0, 0.0, 0.0, 1.0];
const GLOW: Rgba = [1.0, 1.0, 190.0 / 255.0, 1.0];

/// JSON array/object (`{"type":"outer-glow","size":20,...}`) or the `data-fx`-like shorthand -> normalised entries.
pub fn parse_layer_styles(s: &str) -> Result<Vec<Value>, String> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    if !s.starts_with(['[', '{']) {
        return split_top_level(s, ';').iter().filter(|p| !p.is_empty()).map(|p| parse_shorthand(p)).collect();
    }
    match serde_json::from_str(s).map_err(|e| format!("invalid layer style JSON: {e}"))? {
        Value::Array(items) => items.into_iter().map(normalise).collect(),
        item => Ok(vec![normalise(item)?]),
    }
}

fn parse_shorthand(s: &str) -> Result<Value, String> {
    let (name, args) = match s.split_once('(') {
        Some((name, rest)) => {
            let args = rest.trim_end().strip_suffix(')').ok_or_else(|| format!("missing `)` in layer style `{s}`"))?;
            (name, args)
        }
        None => (s, ""),
    };
    let mut entry = Map::new();
    entry.insert("type".to_string(), Value::from(name.trim()));
    for arg in split_top_level(args, ',').iter().filter(|a| !a.is_empty()) {
        match arg.split_once('=') {
            Some((k, v)) => {
                entry.insert(k.trim().to_string(), shorthand_value(v.trim()));
            }
            None => {
                let value = shorthand_value(arg);
                let slot = if value.is_number() { "size" } else { "color" };
                entry.insert(slot.to_string(), value);
            }
        }
    }
    normalise(Value::Object(entry))
}

fn shorthand_value(s: &str) -> Value {
    if s.starts_with(['[', '{', '"'])
        && let Ok(v) = serde_json::from_str(s)
    {
        return v;
    }
    match s {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => s.parse::<f64>().map_or_else(|_| Value::from(s), Value::from),
    }
}

fn normalise(v: Value) -> Result<Value, String> {
    let obj = match v {
        Value::Object(o) => o,
        Value::String(name) => Map::from_iter([("type".to_string(), Value::String(name))]),
        other => return Err(format!("layer style must be an object, got {other}")),
    };
    let name = ["type", "style", "name", "id"].into_iter().find_map(|k| {
        let name = obj.get(k)?.as_str()?;
        Some((k, style_slug(name)?))
    });
    let Some((type_key, slug)) = name else {
        let given = obj.get("type").or_else(|| obj.get("name")).cloned().unwrap_or(Value::Null);
        return Err(format!("unknown layer style {given}"));
    };
    let mut out = Map::new();
    out.insert("type".to_string(), Value::from(slug));
    for (k, v) in obj {
        if k == type_key {
            continue;
        }
        if k == "params"
            && let Value::Object(params) = v
        {
            out.extend(params.into_iter().map(|(k, v)| (snake(&k), v)));
        } else {
            out.insert(snake(&k), v);
        }
    }
    Ok(Value::Object(out))
}

fn style_slug(name: &str) -> Option<&'static str> {
    Some(match key(name).as_str() {
        "dropshadow" | "shadow" => "drop-shadow",
        "innershadow" => "inner-shadow",
        "outerglow" | "glow" => "outer-glow",
        "innerglow" => "inner-glow",
        "bevelemboss" | "bevelandemboss" | "bevel" | "emboss" => "bevel-emboss",
        "satin" => "satin",
        "coloroverlay" => "color-overlay",
        "gradientoverlay" => "gradient-overlay",
        "stroke" => "stroke",
        _ => return None,
    })
}

fn key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.trim().chars() {
        if c.is_ascii_uppercase() && prev_lower {
            out.push('_');
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(if matches!(c, '-' | ' ') { '_' } else { c.to_ascii_lowercase() });
    }
    out
}

struct Reader<'a> {
    entry: &'a Map<String, Value>,
    uid: &'a mut u64,
}

impl Reader<'_> {
    fn get(&self, names: &[&str]) -> Option<&Value> {
        names.iter().find_map(|n| self.entry.get(*n))
    }

    fn property(
        &mut self,
        names: &[&str],
        default: PropValue,
        map: &dyn Fn(&Value) -> Option<PropValue>,
    ) -> Result<Property, String> {
        let id = names.first().copied().unwrap_or_default();
        let mut prop = Property::new(*self.uid, title(id), id, default);
        *self.uid += 1;
        let Some(value) = self.get(names) else { return Ok(prop) };
        if let Some(keys) = keyframes(id, value)? {
            if let Some(v) = keys.first().and_then(|k| map(&k.value)) {
                prop.value = v;
            }
            apply_track(&mut prop, &keys, map);
        } else {
            prop.value = map(value).ok_or_else(|| format!("invalid layer style value for `{id}`: {value}"))?;
        }
        Ok(prop)
    }

    fn num(&mut self, names: &[&str], default: f64) -> Result<Property, String> {
        self.property(names, PropValue::Scalar(default), &|v| number(v).map(PropValue::Scalar))
    }

    fn color(&mut self, names: &[&str], default: Rgba) -> Result<Property, String> {
        self.property(names, PropValue::Color(default), &|v| color(v).map(PropValue::Color))
    }

    fn flag(&self, names: &[&str], default: bool) -> Result<bool, String> {
        let Some(v) = self.get(names) else { return Ok(default) };
        match v {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => n.as_f64().map(|n| n != 0.0),
            Value::String(s) => match key(s).as_str() {
                "true" | "on" | "yes" | "1" => Some(true),
                "false" | "off" | "no" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
        .ok_or_else(|| format!("invalid layer style flag {v}"))
    }

    fn choice<T>(&self, names: &[&str], default: T, parse: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        let Some(v) = self.get(names) else { return Ok(default) };
        v.as_str().and_then(|s| parse(&key(s))).ok_or_else(|| format!("invalid layer style option {v}"))
    }

    fn blend(&self, default: BlendMode) -> Result<BlendMode, String> {
        self.choice(&["blend_mode", "blend", "mode"], default, parse_blend_mode)
    }
}

fn title(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for word in id.split('_') {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = word.chars();
        out.extend(chars.next().map(|c| c.to_ascii_uppercase()));
        out.push_str(chars.as_str());
    }
    out
}

fn keyframes(property: &str, v: &Value) -> Result<Option<Vec<HfKeyframeSpec>>, String> {
    let Value::Array(items) = v else { return Ok(None) };
    if !items.first().is_some_and(Value::is_object) {
        return Ok(None);
    }
    let mut keys = items
        .iter()
        .map(|item| {
            let time = item.get("time").or_else(|| item.get("t")).and_then(number);
            let value = item.get("value").or_else(|| item.get("v"));
            let (Some(time), Some(value)) = (time, value) else {
                return Err(format!("layer style keyframe needs `time` and `value`: {item}"));
            };
            let easing = item.get("easing").or_else(|| item.get("ease")).and_then(Value::as_str).unwrap_or_default();
            Ok(HfKeyframeSpec { property: property.to_string(), time, value: value.clone(), easing: easing.to_string() })
        })
        .collect::<Result<Vec<_>, _>>()?;
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(Some(keys))
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim();
            let s = ["px", "deg", "%"].iter().find_map(|u| s.strip_suffix(u)).unwrap_or(s);
            s.trim().parse().ok()
        }
        _ => None,
    }
    .filter(|v| v.is_finite())
}

fn color(v: &Value) -> Option<Rgba> {
    match v {
        Value::String(s) => parse_color(s),
        Value::Array(c) => match c.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()?.as_slice() {
            [r, g, b] => Some([*r, *g, *b, 1.0]),
            [r, g, b, a] => Some([*r, *g, *b, *a]),
            _ => None,
        },
        _ => None,
    }
}

fn vec2(v: &Value) -> Option<PropValue> {
    match v {
        Value::Array(a) => match a.as_slice() {
            [x, y] => Some(PropValue::Vec2([number(x)?, number(y)?])),
            _ => None,
        },
        Value::String(s) => {
            let mut parts = s.split([' ', ',']).filter(|p| !p.is_empty()).map(|p| p.trim_end_matches("px").parse().ok());
            Some(PropValue::Vec2([parts.next()??, parts.next()??]))
        }
        _ => None,
    }
}

fn gradient_stops(r: &Reader) -> Result<Vec<GradientStop>, String> {
    let Some(v) = r.get(&["stops", "colors", "gradient"]) else {
        let from = r.get(&["from", "start_color"]).map_or(Some(BLACK), color).ok_or("invalid gradient start colour")?;
        let to = r.get(&["to", "end_color"]).map_or(Some(WHITE), color).ok_or("invalid gradient end colour")?;
        return Ok(vec![GradientStop { offset: 0.0, color: from }, GradientStop { offset: 1.0, color: to }]);
    };
    let from_text;
    let items = match v {
        Value::Array(items) => items,
        Value::String(s) => {
            from_text = split_top_level(s, ',').into_iter().map(Value::from).collect::<Vec<_>>();
            &from_text
        }
        _ => return Err(format!("invalid gradient stops {v}")),
    };
    let last = items.len().saturating_sub(1).max(1) as f64;
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let even = i as f64 / last;
            let stop = match item {
                Value::Object(o) => {
                    let offset = o.get("offset").or_else(|| o.get("position")).or_else(|| o.get("pos"));
                    o.get("color").and_then(color).zip(offset.map_or(Some(even), fraction))
                }
                Value::String(s) => match s.trim().rsplit_once(' ') {
                    Some((c, p)) if p.ends_with('%') => parse_color(c.trim()).zip(fraction(&Value::from(p))),
                    _ => parse_color(s).map(|c| (c, even)),
                },
                _ => None,
            };
            let (color, offset) = stop.ok_or_else(|| format!("invalid gradient stop {item}"))?;
            Ok(GradientStop { offset, color })
        })
        .collect()
}

fn fraction(v: &Value) -> Option<f64> {
    let percent = v.as_str().is_some_and(|s| s.trim_end().ends_with('%'));
    number(v).map(|n| if percent { n / 100.0 } else { n })
}

/// Builds any of the 9 AE layer styles from one normalised entry.
pub fn build_layer_style(v: &Value, uid: &mut u64) -> Result<LayerStyle, String> {
    let entry = normalise(v.clone())?;
    let Value::Object(entry) = &entry else { return Err("layer style must be an object".to_string()) };
    let mut r = Reader { entry, uid };
    let enabled = r.flag(&["enabled"], true)?;
    let technique = |s: &str| match s {
        "softer" | "soft" => Some(GlowTechnique::Softer),
        "precise" => Some(GlowTechnique::Precise),
        _ => None,
    };
    let kind = entry.get("type").and_then(Value::as_str).unwrap_or_default();
    Ok(match kind {
        "drop-shadow" => LayerStyle::DropShadow {
            enabled,
            blend_mode: r.blend(BlendMode::Multiply)?,
            color: r.color(&["color"], BLACK)?,
            opacity: r.num(&["opacity"], 75.0)?,
            use_global_light: r.flag(&["use_global_light", "global_light"], false)?,
            angle: r.num(&["angle"], 120.0)?,
            distance: r.num(&["distance"], 5.0)?,
            spread: r.num(&["spread"], 0.0)?,
            size: r.num(&["size", "blur", "softness"], 5.0)?,
            noise: r.num(&["noise"], 0.0)?,
            layer_knocks_out: r.flag(&["layer_knocks_out", "knockout"], true)?,
        },
        "inner-shadow" => LayerStyle::InnerShadow {
            enabled,
            blend_mode: r.blend(BlendMode::Multiply)?,
            color: r.color(&["color"], BLACK)?,
            opacity: r.num(&["opacity"], 75.0)?,
            use_global_light: r.flag(&["use_global_light", "global_light"], false)?,
            angle: r.num(&["angle"], 120.0)?,
            distance: r.num(&["distance"], 5.0)?,
            choke: r.num(&["choke", "spread"], 0.0)?,
            size: r.num(&["size", "blur", "softness"], 5.0)?,
            noise: r.num(&["noise"], 0.0)?,
        },
        "outer-glow" => LayerStyle::OuterGlow {
            enabled,
            blend_mode: r.blend(BlendMode::Screen)?,
            opacity: r.num(&["opacity"], 75.0)?,
            noise: r.num(&["noise"], 0.0)?,
            color: r.color(&["color"], GLOW)?,
            technique: r.choice(&["technique"], GlowTechnique::Softer, technique)?,
            spread: r.num(&["spread"], 0.0)?,
            size: r.num(&["size", "blur", "radius"], 5.0)?,
            range: r.num(&["range"], 50.0)?,
            jitter: r.num(&["jitter"], 0.0)?,
        },
        "inner-glow" => LayerStyle::InnerGlow {
            enabled,
            blend_mode: r.blend(BlendMode::Screen)?,
            opacity: r.num(&["opacity"], 75.0)?,
            noise: r.num(&["noise"], 0.0)?,
            color: r.color(&["color"], GLOW)?,
            technique: r.choice(&["technique"], GlowTechnique::Softer, technique)?,
            source: r.choice(&["source"], GlowSource::Edge, |s| match s {
                "edge" => Some(GlowSource::Edge),
                "center" | "centre" => Some(GlowSource::Center),
                _ => None,
            })?,
            choke: r.num(&["choke", "spread"], 0.0)?,
            size: r.num(&["size", "blur", "radius"], 5.0)?,
            range: r.num(&["range"], 50.0)?,
            jitter: r.num(&["jitter"], 0.0)?,
        },
        "bevel-emboss" => LayerStyle::BevelEmboss {
            enabled,
            style: r.choice(&["style", "bevel_style"], BevelStyle::InnerBevel, |s| match s {
                "outerbevel" | "outer" => Some(BevelStyle::OuterBevel),
                "innerbevel" | "inner" => Some(BevelStyle::InnerBevel),
                "emboss" => Some(BevelStyle::Emboss),
                "pillowemboss" | "pillow" => Some(BevelStyle::PillowEmboss),
                "strokeemboss" => Some(BevelStyle::StrokeEmboss),
                _ => None,
            })?,
            technique: r.choice(&["technique"], BevelTechnique::Smooth, |s| match s {
                "smooth" => Some(BevelTechnique::Smooth),
                "chiselhard" => Some(BevelTechnique::ChiselHard),
                "chiselsoft" => Some(BevelTechnique::ChiselSoft),
                _ => None,
            })?,
            depth: r.num(&["depth"], 100.0)?,
            direction_up: match r.get(&["direction"]) {
                Some(_) => r.choice(&["direction"], true, |s| match s {
                    "up" => Some(true),
                    "down" => Some(false),
                    _ => None,
                })?,
                None => r.flag(&["direction_up"], true)?,
            },
            size: r.num(&["size"], 5.0)?,
            soften: r.num(&["soften"], 0.0)?,
            use_global_light: r.flag(&["use_global_light", "global_light"], false)?,
            angle: r.num(&["angle"], 120.0)?,
            altitude: r.num(&["altitude"], 30.0)?,
            highlight_mode: r.choice(&["highlight_mode"], BlendMode::Screen, parse_blend_mode)?,
            highlight_color: r.color(&["highlight_color"], WHITE)?,
            highlight_opacity: r.num(&["highlight_opacity"], 75.0)?,
            shadow_mode: r.choice(&["shadow_mode"], BlendMode::Multiply, parse_blend_mode)?,
            shadow_color: r.color(&["shadow_color"], BLACK)?,
            shadow_opacity: r.num(&["shadow_opacity"], 75.0)?,
        },
        "satin" => LayerStyle::Satin {
            enabled,
            blend_mode: r.blend(BlendMode::Multiply)?,
            color: r.color(&["color"], BLACK)?,
            opacity: r.num(&["opacity"], 50.0)?,
            angle: r.num(&["angle"], 19.0)?,
            distance: r.num(&["distance"], 11.0)?,
            size: r.num(&["size"], 14.0)?,
            invert: r.flag(&["invert"], true)?,
        },
        "color-overlay" => LayerStyle::ColorOverlay {
            enabled,
            blend_mode: r.blend(BlendMode::Normal)?,
            color: r.color(&["color"], RED)?,
            opacity: r.num(&["opacity"], 100.0)?,
        },
        "gradient-overlay" => LayerStyle::GradientOverlay {
            enabled,
            blend_mode: r.blend(BlendMode::Normal)?,
            opacity: r.num(&["opacity"], 100.0)?,
            kind: r.choice(&["kind", "gradient_type", "style"], GradientKind::Linear, |s| match s {
                "linear" => Some(GradientKind::Linear),
                "radial" => Some(GradientKind::Radial),
                _ => None,
            })?,
            stops: gradient_stops(&r)?,
            angle: r.num(&["angle"], 90.0)?,
            scale: r.num(&["scale"], 100.0)?,
            offset: r.property(&["offset"], PropValue::Vec2([0.0, 0.0]), &vec2)?,
            reverse: r.flag(&["reverse"], false)?,
            align_with_layer: r.flag(&["align_with_layer", "align"], true)?,
        },
        "stroke" => LayerStyle::Stroke {
            enabled,
            blend_mode: r.blend(BlendMode::Normal)?,
            color: r.color(&["color"], RED)?,
            size: r.num(&["size", "width"], 3.0)?,
            position: r.choice(&["position"], StrokePosition::Outside, |s| match s {
                "outside" | "outer" => Some(StrokePosition::Outside),
                "inside" | "inner" => Some(StrokePosition::Inside),
                "center" | "centre" => Some(StrokePosition::Center),
                _ => None,
            })?,
            opacity: r.num(&["opacity"], 100.0)?,
        },
        other => return Err(format!("unknown layer style `{other}`")),
    })
}

/// CSS shadow as a Drop / Inner Shadow style. The style blur has `sigma = size / 2`, which is exactly the CSS
/// definition for a blur radius, so offsets and blur need no correction; a positive spread becomes style spread.
/// The shadow is also painted beneath translucent content (`text-shadow` semantics); see [`box_shadow_to_layer_style`].
pub fn shadow_to_layer_style(s: &Shadow, uid: &mut u64) -> LayerStyle {
    let mut prop = |id: &str, value: PropValue| {
        let p = Property::new(*uid, title(id), id, value);
        *uid += 1;
        p
    };
    let blur = s.blur.max(0.0);
    let grow = s.spread.max(0.0);
    let total = blur + grow;
    let spread = if total > 0.0 { grow / total * 100.0 } else { 0.0 };
    let color = prop("color", PropValue::Color([s.color[0], s.color[1], s.color[2], 1.0]));
    let opacity = prop("opacity", PropValue::Scalar(s.color[3].clamp(0.0, 1.0) * 100.0));
    let angle = prop("angle", PropValue::Scalar(s.dy.atan2(-s.dx).to_degrees()));
    let distance = prop("distance", PropValue::Scalar(s.dx.hypot(s.dy)));
    let size = prop("size", PropValue::Scalar(total));
    let noise = prop("noise", PropValue::Scalar(0.0));
    let (blend_mode, enabled, use_global_light) = (BlendMode::Normal, true, false);
    if s.inset {
        let choke = prop("choke", PropValue::Scalar(spread));
        LayerStyle::InnerShadow { enabled, blend_mode, color, opacity, use_global_light, angle, distance, choke, size, noise }
    } else {
        let spread = prop("spread", PropValue::Scalar(spread));
        LayerStyle::DropShadow {
            enabled,
            blend_mode,
            color,
            opacity,
            use_global_light,
            angle,
            distance,
            spread,
            size,
            noise,
            layer_knocks_out: false,
        }
    }
}

/// [`shadow_to_layer_style`] with `box-shadow` semantics: the shadow is not visible through the box itself.
pub fn box_shadow_to_layer_style(s: &Shadow, uid: &mut u64) -> LayerStyle {
    let mut style = shadow_to_layer_style(s, uid);
    if let LayerStyle::DropShadow { layer_knocks_out, .. } = &mut style {
        *layer_knocks_out = true;
    }
    style
}

/// Engine style -> normalised entry (static values at t=0).
pub fn layer_style_to_json(s: &LayerStyle) -> Value {
    let (mut out, props): (Value, &[&str]) = match s {
        LayerStyle::DropShadow { blend_mode, use_global_light, layer_knocks_out, .. } => (
            json!({"type": "drop-shadow", "blend_mode": blend_mode_slug(*blend_mode),
                "use_global_light": use_global_light, "layer_knocks_out": layer_knocks_out}),
            &["color", "opacity", "angle", "distance", "spread", "size", "noise"],
        ),
        LayerStyle::InnerShadow { blend_mode, use_global_light, .. } => (
            json!({"type": "inner-shadow", "blend_mode": blend_mode_slug(*blend_mode), "use_global_light": use_global_light}),
            &["color", "opacity", "angle", "distance", "choke", "size", "noise"],
        ),
        LayerStyle::OuterGlow { blend_mode, technique, .. } => (
            json!({"type": "outer-glow", "blend_mode": blend_mode_slug(*blend_mode), "technique": glow_technique(*technique)}),
            &["opacity", "noise", "color", "spread", "size", "range", "jitter"],
        ),
        LayerStyle::InnerGlow { blend_mode, technique, source, .. } => (
            json!({"type": "inner-glow", "blend_mode": blend_mode_slug(*blend_mode), "technique": glow_technique(*technique),
                "source": match source { GlowSource::Edge => "edge", GlowSource::Center => "center" }}),
            &["opacity", "noise", "color", "choke", "size", "range", "jitter"],
        ),
        LayerStyle::BevelEmboss { style, technique, direction_up, use_global_light, highlight_mode, shadow_mode, .. } => (
            json!({"type": "bevel-emboss",
                "style": match style {
                    BevelStyle::OuterBevel => "outer-bevel",
                    BevelStyle::InnerBevel => "inner-bevel",
                    BevelStyle::Emboss => "emboss",
                    BevelStyle::PillowEmboss => "pillow-emboss",
                    BevelStyle::StrokeEmboss => "stroke-emboss",
                },
                "technique": match technique {
                    BevelTechnique::Smooth => "smooth",
                    BevelTechnique::ChiselHard => "chisel-hard",
                    BevelTechnique::ChiselSoft => "chisel-soft",
                },
                "direction": if *direction_up { "up" } else { "down" },
                "use_global_light": use_global_light,
                "highlight_mode": blend_mode_slug(*highlight_mode),
                "shadow_mode": blend_mode_slug(*shadow_mode)}),
            &[
                "depth",
                "size",
                "soften",
                "angle",
                "altitude",
                "highlight_color",
                "highlight_opacity",
                "shadow_color",
                "shadow_opacity",
            ],
        ),
        LayerStyle::Satin { blend_mode, invert, .. } => (
            json!({"type": "satin", "blend_mode": blend_mode_slug(*blend_mode), "invert": invert}),
            &["color", "opacity", "angle", "distance", "size"],
        ),
        LayerStyle::ColorOverlay { blend_mode, .. } => {
            (json!({"type": "color-overlay", "blend_mode": blend_mode_slug(*blend_mode)}), &["color", "opacity"])
        }
        LayerStyle::GradientOverlay { blend_mode, kind, stops, reverse, align_with_layer, .. } => (
            json!({"type": "gradient-overlay", "blend_mode": blend_mode_slug(*blend_mode),
                "kind": match kind { GradientKind::Linear => "linear", GradientKind::Radial => "radial" },
                "stops": stops.iter().map(|s| json!({"offset": s.offset, "color": format_color(s.color)})).collect::<Vec<_>>(),
                "reverse": reverse, "align_with_layer": align_with_layer}),
            &["opacity", "angle", "scale", "offset"],
        ),
        LayerStyle::Stroke { blend_mode, position, .. } => (
            json!({"type": "stroke", "blend_mode": blend_mode_slug(*blend_mode),
                "position": match position {
                    StrokePosition::Outside => "outside",
                    StrokePosition::Inside => "inside",
                    StrokePosition::Center => "center",
                }}),
            &["color", "size", "opacity"],
        ),
    };
    if let Value::Object(o) = &mut out {
        o.insert("enabled".to_string(), Value::Bool(s.enabled()));
        for name in props {
            let value = match s.property_by_name(name).map(|p| p.eval_at(0.0)) {
                Some(PropValue::Color(c)) => Value::from(format_color(c)),
                Some(PropValue::Vec2(v)) => json!(v),
                Some(v) => json!(v.as_f64()),
                None => continue,
            };
            o.insert((*name).to_string(), value);
        }
    }
    out
}

fn glow_technique(t: GlowTechnique) -> &'static str {
    match t {
        GlowTechnique::Softer => "softer",
        GlowTechnique::Precise => "precise",
    }
}

#[cfg(test)]
mod tests {
    use rattlefx_engine::compositor::styles::apply_layer_styles;
    use rattlefx_engine::model::{GlobalLight, ImageF32};

    use super::*;

    const TYPES: [&str; 9] = [
        "drop-shadow",
        "inner-shadow",
        "outer-glow",
        "inner-glow",
        "bevel-emboss",
        "satin",
        "color-overlay",
        "gradient-overlay",
        "stroke",
    ];

    fn scalar(s: &LayerStyle, name: &str) -> f64 {
        s.property_by_name(name).and_then(|p| p.eval_at(0.0).as_f64()).unwrap()
    }

    #[test]
    fn shorthand_parses_and_builds() {
        let v = parse_layer_styles("drop-shadow(color=#000,opacity=50,distance=10,size=20); Stroke(4, rgb(255, 255, 255))").unwrap();
        assert_eq!(v.len(), 2);
        let mut uid = 1;
        let shadow = build_layer_style(&v[0], &mut uid).unwrap();
        assert_eq!((scalar(&shadow, "opacity"), scalar(&shadow, "distance"), scalar(&shadow, "angle")), (50.0, 10.0, 120.0));
        let stroke = build_layer_style(&v[1], &mut uid).unwrap();
        assert_eq!(scalar(&stroke, "size"), 4.0);
        assert_eq!(stroke.property_by_name("color").unwrap().value, PropValue::Color(WHITE));
    }

    #[test]
    fn all_nine_types_round_trip_through_json() {
        for t in TYPES {
            let mut uid = 1;
            let style = build_layer_style(&json!({ "type": t.replace('-', " ").to_uppercase() }), &mut uid).unwrap();
            let v = layer_style_to_json(&style);
            assert_eq!(v["type"], t);
            let mut uid = 1;
            let back = build_layer_style(&v, &mut uid).unwrap();
            assert_eq!(layer_style_to_json(&back), v, "{t}");
        }
    }

    #[test]
    fn json_aliases_and_errors() {
        let v = parse_layer_styles(r#"{"type":"BevelEmboss","style":"pillowEmboss","highlightOpacity":20,"direction":"down"}"#).unwrap();
        let mut uid = 1;
        let style = build_layer_style(&v[0], &mut uid).unwrap();
        assert!(matches!(style, LayerStyle::BevelEmboss { style: BevelStyle::PillowEmboss, direction_up: false, .. }));
        assert_eq!(scalar(&style, "highlight_opacity"), 20.0);
        assert!(parse_layer_styles("sparkle(size=3)").is_err());
        assert!(parse_layer_styles("[{").is_err());
        assert!(build_layer_style(&json!({"type": "stroke", "size": "big"}), &mut uid).is_err());
        assert_eq!(parse_layer_styles("none"), Ok(Vec::new()));
    }

    #[test]
    fn animated_parameters_become_keyframes() {
        let v = json!({"type": "stroke", "size": [{"time": 1, "value": 10}, {"time": 0, "value": 2}]});
        let mut uid = 1;
        let style = build_layer_style(&v, &mut uid).unwrap();
        let size = style.property_by_name("size").unwrap();
        assert_eq!(size.eval_at(0.0).as_f64(), Some(2.0));
        assert_eq!(size.eval_at(1.0).as_f64(), Some(10.0));
    }

    #[test]
    fn gradient_stops_accept_css_text() {
        let mut uid = 1;
        let v = json!({"type": "gradient-overlay", "stops": "#ff0000, #00ff00 25%, #0000ff"});
        let LayerStyle::GradientOverlay { stops, .. } = build_layer_style(&v, &mut uid).unwrap() else { panic!() };
        assert_eq!(stops.iter().map(|s| s.offset).collect::<Vec<_>>(), [0.0, 0.25, 1.0]);
        assert_eq!(stops[1].color, [0.0, 1.0, 0.0, 1.0]);
    }

    fn block() -> ImageF32 {
        let mut img = ImageF32::new(120, 120);
        for y in 0..60 {
            for x in 0..60 {
                img.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
            }
        }
        img
    }

    #[test]
    fn css_shadow_offset_and_blur_match_gaussian() {
        let shadow = Shadow { dx: 30.0, dy: 20.0, blur: 16.0, spread: 0.0, color: [0.0, 0.0, 0.0, 0.5], inset: false };
        let mut uid = 1;
        let style = shadow_to_layer_style(&shadow, &mut uid);
        let out = apply_layer_styles(&block(), &[style], GlobalLight::default(), 0.0);
        // Vertical edge of the shifted block is at x = 90; sigma = 8, so one sigma outside is Phi(-1) = 0.1587.
        for (x, phi) in [(90, 0.4751), (98, 0.1439), (82, 0.8259), (106, 0.0195)] {
            let a = f64::from(out.get_pixel(x, 50)[3]);
            assert!((a - 0.5 * phi).abs() < 0.01, "x={x} alpha={a}");
        }
    }

    #[test]
    fn css_spread_grows_the_shadow() {
        let shadow = Shadow { dx: 0.0, dy: 0.0, blur: 0.0, spread: 10.0, color: BLACK, inset: false };
        let mut uid = 1;
        let out = apply_layer_styles(&block(), &[box_shadow_to_layer_style(&shadow, &mut uid)], GlobalLight::default(), 0.0);
        assert!(out.get_pixel(67, 30)[3] > 0.95);
        assert!(out.get_pixel(73, 30)[3] < 0.05);
    }
}
