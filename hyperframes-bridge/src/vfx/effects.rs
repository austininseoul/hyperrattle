//! `data-effect` / `data-fx` parsing and mapping onto the engine's 308 effects and 84 presets.
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use rattlefx_engine::effects::types::{AnimationPreset, EffectParamKind, EffectParamSpec, EffectSpec};
use rattlefx_engine::effects::{builtin_presets, effect_catalog};
use rattlefx_engine::model::{EffectInstance, KeyInterp, Layer, PropValue, Property};
use serde_json::{Map, Value, json};

use crate::api::{HfEffectSpec, HfKeyframeSpec};

const MAX_CALLS: usize = 256;

/// Common HTML-author names, only where the target really performs that operation.
const EFFECT_ALIASES: &[(&str, &str)] = &[
    ("blur", "ec.blur.gaussian"),
    ("boxblur", "ec.blur.fastbox"),
    ("motionblur", "ec.blur.directional"),
    ("zoomblur", "ec.blur.radial"),
    ("lensblur", "ec.blur.cameralens"),
    ("bokeh", "ec.blur.cameralens"),
    ("bloom", "ec.stylize.glow"),
    ("shadow", "ec.perspective.dropshadow"),
    ("chromaticaberration", "ec.vr.chromaticaberrations"),
    ("rgbsplit", "ec.vr.chromaticaberrations"),
    ("grain", "ec.noise.addgrain"),
    ("filmgrain", "ec.noise.addgrain"),
    ("glitch", "ec.vr.digitalglitch"),
    ("godrays", "ec.generate.cclightrays"),
    ("lightburst", "ec.generate.cclightburst"),
    ("shine", "ec.generate.cclightsweep"),
    ("pixelate", "ec.stylize.mosaic"),
    ("lut", "ec.utility.applylut"),
    ("displacement", "ec.distort.displacementmap"),
    ("wave", "ec.distort.wavewarp"),
    ("particles", "ec.sim.ccparticlesystems2"),
    ("snow", "ec.sim.ccsnowfall"),
    ("rain", "ec.sim.ccrainfall"),
    ("gradient", "ec.generate.gradientramp"),
    ("fourcolorgradient", "ec.generate.fourcolor"),
    ("grayscale", "ec.color.blackwhite"),
    ("greyscale", "ec.color.blackwhite"),
    ("monochrome", "ec.color.blackwhite"),
    ("blackandwhite", "ec.color.blackwhite"),
    ("hue", "ec.color.huesaturation"),
    ("saturation", "ec.color.huesaturation"),
    ("brightness", "ec.color.brightnesscontrast"),
    ("contrast", "ec.color.brightnesscontrast"),
    ("colorgrade", "ec.color.lumetri"),
    ("lumetri", "ec.color.lumetri"),
    ("edgedetect", "ec.stylize.findedges"),
    ("chromakey", "ec.keying.keylight"),
    ("greenscreen", "ec.keying.keylight"),
];

const RADIUS: &[&str] = &[
    "blurriness", "blur_radius", "radius", "glow_radius", "max_radius", "blur_length", "twirl_radius", "size",
    "brush_size",
];

/// Generic parameter words -> candidate parameter ids, best first.
const PARAM_ALIASES: &[(&str, &[&str])] = &[
    ("radius", RADIUS),
    ("size", RADIUS),
    ("blur", RADIUS),
    ("intensity", &["intensity", "glow_intensity", "sweep_intensity", "light_intensity", "flare_brightness", "master_amplitude", "sharpen_amount", "amount", "strength"]),
    ("threshold", &["threshold", "glow_threshold", "luma_threshold", "edge_threshold", "level"]),
    ("color", &["color", "shadow_color", "fill_color", "light_color", "strobe_color", "tint_color", "key_color", "screen_color", "color_a"]),
    ("amount", &["amount", "amount_to_tint", "sharpen_amount", "scatter_amount", "intensity", "strength", "completion"]),
    ("strength", &["strength", "screen_strength", "intensity", "glow_intensity", "sharpen_amount", "amount"]),
    ("angle", &["angle", "direction", "rotation", "wipe_angle", "light_angle", "rotate", "start_angle"]),
    ("distance", &["distance", "projection_distance", "blur_length", "reach"]),
    ("opacity", &["opacity", "source_opacity", "surface_opacity", "brush_opacity", "edge_opacity", "box_opacity"]),
    ("softness", &["softness", "edge_softness", "feather", "edge_feather", "warp_softness"]),
    ("feather", &["feather", "edge_feather", "softness"]),
    ("seed", &["seed", "random_seed", "distortion_seed"]),
    ("evolution", &["evolution", "phase", "ripple_phase", "noise_phase"]),
    ("scale", &["scale", "magnification", "size", "scale_width"]),
    ("speed", &["speed", "wave_speed", "animation_speed", "bubble_speed", "noise_animation_speed"]),
    ("count", &["num_echoes", "flakes", "drops", "star_count", "segments", "birth_rate", "particles_per_second"]),
    ("progress", &["completion"]),
];

struct Index {
    keys: HashMap<String, &'static EffectSpec>,
    ids: HashMap<&'static str, &'static EffectSpec>,
    slugs: HashMap<&'static str, String>,
}

fn norm(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn kebab(s: &str) -> String {
    let lower = s.to_ascii_lowercase().replace('&', " and ");
    lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("-")
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut keys = HashMap::new();
        let mut ids = HashMap::new();
        let mut slugs = HashMap::new();
        for spec in effect_catalog() {
            ids.insert(spec.id.as_str(), spec);
            let mut slug = kebab(&spec.name);
            if keys.contains_key(&norm(&slug)) {
                let category = spec.id.split('.').nth(1).unwrap_or_default();
                slug = format!("{category}-{slug}");
            }
            keys.entry(norm(&slug)).or_insert(spec);
            keys.entry(norm(&spec.name)).or_insert(spec);
            slugs.insert(spec.id.as_str(), slug);
        }
        for spec in effect_catalog() {
            keys.entry(norm(&spec.id)).or_insert(spec);
        }
        for (alias, id) in EFFECT_ALIASES {
            if let Some(spec) = ids.get(id) {
                keys.entry((*alias).to_string()).or_insert(spec);
            }
        }
        let mut tails: HashMap<String, Option<&'static EffectSpec>> = HashMap::new();
        for spec in effect_catalog() {
            let tail = norm(spec.id.rsplit('.').next().unwrap_or_default());
            tails.entry(tail).and_modify(|t| *t = None).or_insert(Some(spec));
        }
        for (tail, spec) in tails {
            if let Some(spec) = spec {
                keys.entry(tail).or_insert(spec);
            }
        }
        Index { keys, ids, slugs }
    })
}

/// Exact id, display name, kebab/snake/camel slug (`gaussian-blur`), unique id tail, or common alias
/// (`bloom` -> Glow). Never returns a wrong-but-similar effect; see [`closest_effects`].
pub fn resolve_effect(name: &str) -> Option<&'static EffectSpec> {
    let name = name.trim();
    let idx = index();
    idx.ids.get(name).copied().or_else(|| idx.keys.get(&norm(name)).copied())
}

/// Canonical shorthand slug; `resolve_effect(slug(spec))` returns the same spec for all 308.
pub fn effect_slug(spec: &EffectSpec) -> String {
    index().slugs.get(spec.id.as_str()).cloned().unwrap_or_else(|| kebab(&spec.name))
}

/// Optimal string alignment (Damerau-Levenshtein) distance.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().take(64).collect();
    let b: Vec<char> = b.chars().take(64).collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

pub fn closest_effects(name: &str, n: usize) -> Vec<String> {
    let query = norm(name);
    let tokens = kebab(name);
    let mut scored: Vec<(i64, String)> = effect_catalog()
        .iter()
        .map(|spec| {
            let slug = effect_slug(spec);
            let overlap = tokens.split('-').filter(|t| slug.split('-').any(|s| s == *t)).count();
            (distance(&query, &norm(&slug)) as i64 * 2 - overlap as i64 * 3, slug)
        })
        .collect();
    scored.sort();
    scored.into_iter().take(n).map(|(_, s)| s).collect()
}

pub fn resolve_preset(name: &str) -> Option<&'static AnimationPreset> {
    static PRESETS: OnceLock<Vec<AnimationPreset>> = OnceLock::new();
    let all = PRESETS.get_or_init(builtin_presets);
    let name = name.trim();
    let key = norm(name);
    if key.is_empty() {
        return None;
    }
    all.iter()
        .find(|p| p.id.eq_ignore_ascii_case(name))
        .or_else(|| all.iter().find(|p| norm(&p.name) == key))
        .or_else(|| {
            let mut tails = all.iter().filter(|p| norm(p.id.rsplit('.').next().unwrap_or_default()) == key);
            tails.next().filter(|_| tails.next().is_none())
        })
}

fn param_index(spec: &EffectSpec, name: &str) -> Option<usize> {
    let name = name.trim();
    let params = &spec.params;
    let key = norm(name);
    if key.is_empty() {
        return None;
    }
    params
        .iter()
        .position(|p| p.id == name)
        .or_else(|| params.iter().position(|p| p.name == name))
        .or_else(|| params.iter().position(|p| p.legacy_names.iter().any(|l| l == name)))
        .or_else(|| {
            params.iter().position(|p| {
                norm(&p.id) == key || norm(&p.name) == key || p.legacy_names.iter().any(|l| norm(l) == key)
            })
        })
        .or_else(|| {
            let (_, candidates) = PARAM_ALIASES.iter().find(|(a, _)| *a == key)?;
            candidates.iter().find_map(|c| params.iter().position(|p| p.id == *c))
        })
        .or_else(|| {
            if key.len() < 3 {
                return None;
            }
            let mut hits = params.iter().enumerate().filter(|(_, p)| norm(&p.id).contains(&key) || norm(&p.name).contains(&key));
            let first = hits.next()?;
            hits.next().is_none().then_some(first.0)
        })
}

fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    let s = ["px", "%", "deg", "s"].iter().find_map(|u| s.strip_suffix(u)).unwrap_or(s);
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Components of `[a,b]`, `a b`, `a,b` or a JSON array; `percent_scale` applies to `%` entries.
fn components(v: &Value, percent_scale: f64) -> Option<Vec<f64>> {
    let part = |s: &str| number(s).map(|n| if s.trim().ends_with('%') { n * percent_scale } else { n });
    match v {
        Value::Array(a) if a.len() <= 4 => a
            .iter()
            .map(|x| x.as_f64().or_else(|| x.as_str().and_then(part)))
            .collect(),
        Value::String(s) => s
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .take(5)
            .map(part)
            .collect(),
        _ => None,
    }
}

fn color(v: &Value) -> Option<[f64; 4]> {
    if let Value::String(s) = v {
        let s = s.trim().to_ascii_lowercase();
        if let Some(hex) = s.strip_prefix('#') {
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let wide: String = match hex.len() {
                3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
                6 | 8 => hex.to_string(),
                _ => return None,
            };
            let mut out = [1.0; 4];
            for (i, slot) in out.iter_mut().enumerate().take(wide.len() / 2) {
                *slot = f64::from(u8::from_str_radix(wide.get(i * 2..i * 2 + 2)?, 16).ok()?) / 255.0;
            }
            return Some(out);
        }
        if let Some(body) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")) {
            let mut out = [1.0; 4];
            let mut count = 0;
            let parts = body.strip_suffix(')')?.split(|c: char| c == ',' || c == '/' || c.is_whitespace());
            for t in parts.filter(|t| !t.is_empty()) {
                let n = number(t)?;
                *out.get_mut(count)? = match (t.ends_with('%'), count) {
                    (true, _) => n / 100.0,
                    (false, 3) => n,
                    (false, _) => n / 255.0,
                };
                count += 1;
            }
            return (count >= 3).then_some(out);
        }
        let named = match s.as_str() {
            "white" => Some([1.0, 1.0, 1.0, 1.0]),
            "black" => Some([0.0, 0.0, 0.0, 1.0]),
            "red" => Some([1.0, 0.0, 0.0, 1.0]),
            "green" => Some([0.0, 128.0 / 255.0, 0.0, 1.0]),
            "lime" => Some([0.0, 1.0, 0.0, 1.0]),
            "blue" => Some([0.0, 0.0, 1.0, 1.0]),
            "yellow" => Some([1.0, 1.0, 0.0, 1.0]),
            "cyan" => Some([0.0, 1.0, 1.0, 1.0]),
            "magenta" => Some([1.0, 0.0, 1.0, 1.0]),
            "orange" => Some([1.0, 165.0 / 255.0, 0.0, 1.0]),
            "gray" | "grey" => Some([128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]),
            "transparent" => Some([0.0; 4]),
            _ => None,
        };
        if named.is_some() {
            return named;
        }
    }
    let c = components(v, 0.01)?;
    // Arrays are 0..1 (HDR allowed); anything far above that range is 8-bit.
    let div = if c.iter().take(3).any(|x| *x > 4.0) { 255.0 } else { 1.0 };
    match c.as_slice() {
        [r, g, b] => Some([r / div, g / div, b / div, 1.0]),
        [r, g, b, a] => Some([r / div, g / div, b / div, if *a > 1.0 { a / 255.0 } else { *a }]),
        _ => None,
    }
}

/// Converts a JSON value to the parameter's kind; the flag reports clamping to the parameter range.
fn coerce(p: &EffectParamSpec, v: &Value) -> Option<(PropValue, bool)> {
    let scalar = || match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => number(s),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    let value = match p.kind {
        EffectParamKind::Scalar | EffectParamKind::Slider | EffectParamKind::Angle => {
            let raw = scalar()?;
            let low = p.min.map_or(raw, |m| raw.max(m));
            let x = p.max.map_or(low, |m| low.min(m));
            return Some((PropValue::Scalar(x), x != raw));
        }
        EffectParamKind::Checkbox => PropValue::Bool(match v {
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => true,
                "false" | "off" | "no" | "0" => false,
                _ => return None,
            },
            _ => scalar()? != 0.0,
        }),
        EffectParamKind::Popup => {
            let by_name = v.as_str().and_then(|s| p.options.iter().position(|o| norm(o) == norm(s) && !norm(s).is_empty()));
            let i = match by_name {
                Some(i) => i,
                None => {
                    let x = scalar()?;
                    if x < 0.0 || x.fract() != 0.0 || x >= p.options.len() as f64 {
                        return None;
                    }
                    x as usize
                }
            };
            PropValue::Enum(i32::try_from(i).ok()?)
        }
        // `%` becomes a 0..1 fraction, which effects resolve against the frame size.
        EffectParamKind::Point2D => match components(v, 0.01)?.as_slice() {
            [x, y] => PropValue::Vec2([*x, *y]),
            _ => return None,
        },
        EffectParamKind::Point3D => match components(v, 0.01)?.as_slice() {
            [x, y] => PropValue::Vec3([*x, *y, 0.0]),
            [x, y, z] => PropValue::Vec3([*x, *y, *z]),
            _ => return None,
        },
        EffectParamKind::Color => PropValue::Color(color(v)?),
        EffectParamKind::Text => PropValue::Text(match v {
            Value::String(s) => s.clone(),
            Value::Number(_) | Value::Bool(_) => v.to_string(),
            _ => return None,
        }),
        EffectParamKind::LayerRef => PropValue::LayerRef(match v {
            Value::Null => None,
            _ => {
                let id = scalar().filter(|x| *x >= 0.0 && x.fract() == 0.0)?;
                Some(v.as_u64().unwrap_or(id as u64))
            }
        }),
        EffectParamKind::Curves => serde_json::from_value(v.clone()).ok()?,
    };
    Some((value, false))
}

/// Splits at top-level `,`/`;`, respecting brackets and quotes.
fn split_args(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0usize, None, 0);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',' | ';') if depth == 0 => {
                out.extend(s.get(start..i));
                start = i + 1;
            }
            _ => {}
        }
    }
    out.extend(s.get(start..));
    out.into_iter().map(str::trim).filter(|a| !a.is_empty()).collect()
}

/// Splits `name(args) name; ...` into `(name, args)` pairs.
fn split_calls(s: &str) -> Vec<(&str, &str)> {
    let is_sep = |c: char| c.is_whitespace() || c == ';' || c == ',';
    let mut out = Vec::new();
    let mut rest = s.trim_start_matches(is_sep);
    while !rest.is_empty() && out.len() < MAX_CALLS {
        let end = rest.find(|c: char| is_sep(c) || c == '(').unwrap_or(rest.len());
        let (name, tail) = rest.split_at(end);
        let trimmed = tail.trim_start();
        let (args, after) = match trimmed.strip_prefix('(') {
            Some(body) => {
                let (mut depth, mut quote, mut close) = (0usize, None, None);
                for (i, c) in body.char_indices() {
                    match (quote, c) {
                        (Some(q), _) if c == q => quote = None,
                        (Some(_), _) => {}
                        (None, '"' | '\'') => quote = Some(c),
                        (None, '(') => depth += 1,
                        (None, ')') if depth == 0 => {
                            close = Some(i);
                            break;
                        }
                        (None, ')') => depth -= 1,
                        _ => {}
                    }
                }
                match close {
                    Some(i) => (body.get(..i).unwrap_or_default(), body.get(i + 1..).unwrap_or_default()),
                    None => (body, ""),
                }
            }
            None => ("", tail),
        };
        out.push((name, args));
        rest = after.trim_start_matches(is_sep);
    }
    out
}

fn shorthand_value(raw: &str) -> Value {
    let s = raw.trim();
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|t| t.strip_suffix(q)) {
            return Value::String(inner.to_string());
        }
    }
    if s.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if s.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if let Some(n) = number(s) {
        return json!(n);
    }
    if (s.starts_with('[') || s.starts_with('{'))
        && let Ok(v) = serde_json::from_str(s)
    {
        return v;
    }
    let parts: Vec<&str> = s.trim_start_matches('[').trim_end_matches(']').split_whitespace().collect();
    if (2..=4).contains(&parts.len())
        && !s.contains('%')
        && let Some(nums) = parts.iter().map(|p| number(p.trim_end_matches(','))).collect::<Option<Vec<_>>>()
    {
        return json!(nums);
    }
    Value::String(s.to_string())
}

/// Parameter id that the next positional value of this shape fills.
fn positional(spec: &EffectSpec, value: &Value, taken: &BTreeMap<String, Value>) -> Option<String> {
    use EffectParamKind as K;
    spec.params
        .iter()
        .filter(|p| !taken.contains_key(&p.id))
        .find(|p| match value {
            Value::Number(_) => matches!(p.kind, K::Scalar | K::Slider | K::Angle),
            Value::Bool(_) => p.kind == K::Checkbox,
            Value::Array(_) => matches!(p.kind, K::Point2D | K::Point3D | K::Color),
            Value::String(_) if color(value).is_some() => p.kind == K::Color,
            _ => matches!(p.kind, K::Popup | K::Text),
        })
        .map(|p| p.id.clone())
}

fn new_spec(name: &str, warnings: &mut Vec<String>) -> (HfEffectSpec, Option<&'static EffectSpec>) {
    let spec = resolve_effect(name);
    if spec.is_none() {
        warnings.push(format!("unknown effect '{name}'; closest: {}", closest_effects(name, 3).join(", ")));
    }
    let out = HfEffectSpec {
        effect_id: spec.map_or_else(|| name.to_string(), |s| s.id.clone()),
        display_name: spec.map_or_else(|| name.to_string(), |s| s.name.clone()),
        enabled: true,
        params: BTreeMap::new(),
    };
    (out, spec)
}

/// `glow(radius=24,intensity=1.5); gaussian-blur(8)`. Unknown names are kept verbatim in `effect_id`
/// (so round trips are lossless) and reported in the warnings.
pub fn parse_fx_shorthand(s: &str) -> (Vec<HfEffectSpec>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for (raw_name, args) in split_calls(s) {
        let (name, disabled) = match raw_name.strip_prefix('!') {
            Some(n) => (n, true),
            None => (raw_name, false),
        };
        if name.is_empty() {
            warnings.push("effect call without a name ignored".to_string());
            continue;
        }
        let (mut effect, spec) = new_spec(name, &mut warnings);
        effect.enabled = !disabled;
        let mut unnamed = Vec::new();
        for arg in split_args(args) {
            let split = arg
                .find(['=', ':', '(', '"', '\'', '['])
                .filter(|&i| arg.get(i..).is_some_and(|t| t.starts_with(['=', ':'])));
            match split {
                Some(i) => {
                    let key = arg.get(..i).unwrap_or_default().trim();
                    let value = shorthand_value(arg.get(i + 1..).unwrap_or_default());
                    if key.eq_ignore_ascii_case("enabled") {
                        effect.enabled = !matches!(value, Value::Bool(false)) && value != json!(0.0);
                    } else {
                        effect.params.insert(key.to_string(), value);
                    }
                }
                None => unnamed.push(shorthand_value(arg)),
            }
        }
        // Named arguments claim their parameters first so positional ones skip them.
        let mut taken: BTreeMap<String, Value> = spec.map_or_else(BTreeMap::new, |spec| {
            effect
                .params
                .keys()
                .filter_map(|k| param_index(spec, k).and_then(|i| spec.params.get(i)))
                .map(|p| (p.id.clone(), Value::Null))
                .collect()
        });
        for (n, value) in unnamed.into_iter().enumerate() {
            let key = match spec {
                Some(spec) => positional(spec, &value, &taken),
                None => Some(n.to_string()),
            };
            match key {
                Some(key) => {
                    taken.insert(key.clone(), Value::Null);
                    effect.params.insert(key, value);
                }
                None => warnings.push(format!("{name}: no parameter accepts positional value {value}")),
            }
        }
        out.push(effect);
    }
    (out, warnings)
}

fn effect_from_object(o: &Map<String, Value>, warnings: &mut Vec<String>) -> Result<HfEffectSpec, String> {
    const ID_KEYS: [&str; 5] = ["effect_id", "id", "effect", "name", "type"];
    let (id_key, name) = ID_KEYS
        .iter()
        .find_map(|k| o.get(*k).and_then(Value::as_str).map(|v| (*k, v)))
        .ok_or_else(|| "effect object needs effect_id, id, effect, name or type".to_string())?;
    let (mut effect, _) = new_spec(name, warnings);
    for (key, value) in o {
        match key.as_str() {
            "enabled" => effect.enabled = value.as_bool().unwrap_or(value != "false"),
            "params" => match value {
                Value::Object(p) => effect.params.extend(p.iter().map(|(k, v)| (k.clone(), v.clone()))),
                _ => warnings.push(format!("{name}: 'params' must be an object")),
            },
            "display_name" => {}
            "name" if id_key != "name" => {}
            k if k == id_key => {}
            _ => {
                effect.params.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    Ok(effect)
}

/// JSON array / object / string forms: `[{"effect_id"|"id"|"effect"|"name"|"type": .., "params": {..}, "enabled": ..}]`;
/// inline params beside the id are accepted.
pub fn parse_effect_json(s: &str) -> Result<(Vec<HfEffectSpec>, Vec<String>), String> {
    let root: Value = serde_json::from_str(s).map_err(|e| format!("invalid effect JSON: {e}"))?;
    let items = match &root {
        Value::Array(a) => a.as_slice(),
        other => std::slice::from_ref(other),
    };
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for item in items.iter().take(MAX_CALLS) {
        match item {
            Value::String(s) => {
                let (effects, w) = parse_fx_shorthand(s);
                out.extend(effects);
                warnings.extend(w);
            }
            Value::Object(o) => out.push(effect_from_object(o, &mut warnings)?),
            other => return Err(format!("effect entry must be an object or string, got {other}")),
        }
    }
    Ok((out, warnings))
}

/// Compact canonical JSON for `data-effect`.
pub fn effects_to_json(e: &[HfEffectSpec]) -> String {
    let items: Vec<Value> = e
        .iter()
        .map(|e| {
            let mut o = Map::new();
            o.insert("effect_id".into(), json!(e.effect_id));
            if !e.enabled {
                o.insert("enabled".into(), json!(false));
            }
            if !e.params.is_empty() {
                o.insert("params".into(), json!(e.params));
            }
            Value::Object(o)
        })
        .collect();
    Value::Array(items).to_string()
}

fn apply_param(prop: &mut Property, p: &EffectParamSpec, value: &Value, warnings: &mut Vec<String>) {
    let bad = |v: &Value| format!("invalid value {v} for parameter '{}' ({:?})", p.id, p.kind);
    if let Some(expression) = value.get("expression").and_then(Value::as_str) {
        prop.expression = Some(expression.to_string());
        prop.expression_enabled = true;
        if let Some(base) = value.get("value") {
            apply_param(prop, p, base, warnings);
        }
        return;
    }
    let keyed = value.as_array().filter(|a| a.first().is_some_and(|k| k.get("time").is_some()));
    if let Some(entries) = keyed {
        let mut keys = Vec::with_capacity(entries.len());
        for entry in entries {
            let time = entry.get("time").and_then(Value::as_f64);
            match (time, entry.get("value")) {
                (Some(time), Some(v)) if coerce(p, v).is_some() => keys.push(HfKeyframeSpec {
                    property: p.id.clone(),
                    time,
                    value: v.clone(),
                    easing: entry.get("easing").and_then(Value::as_str).unwrap_or_default().to_string(),
                }),
                _ => warnings.push(bad(entry)),
            }
        }
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        if let Some((first, _)) = keys.first().and_then(|k| coerce(p, &k.value)) {
            prop.value = first;
            crate::anim::apply_track(prop, &keys, &|v| coerce(p, v).map(|c| c.0));
        }
        return;
    }
    match coerce(p, value) {
        Some((v, clamped)) => {
            if clamped {
                warnings.push(format!("parameter '{}' clamped from {value} to its range", p.id));
            }
            prop.value = v;
        }
        None => warnings.push(bad(value)),
    }
}

fn instantiate(spec: &EffectSpec, uid: &mut u64) -> EffectInstance {
    let mut next = || {
        let id = *uid;
        *uid = uid.saturating_add(1);
        id
    };
    let effect_uid = next();
    let params = spec.params.iter().map(|p| Property::new(next(), p.name.clone(), p.id.clone(), p.default.clone())).collect();
    EffectInstance::new(effect_uid, spec.id.clone(), spec.name.clone(), params)
}

/// Instantiates with defaults then applies params (matched by id, name, legacy name, slug, or common alias;
/// values coerced to the parameter kind: colours, points, enums by option name, bools, angles). The strings are warnings.
pub fn build_effect(e: &HfEffectSpec, uid: &mut u64) -> Result<(EffectInstance, Vec<String>), String> {
    let spec = resolve_effect(&e.effect_id).ok_or_else(|| {
        format!("unknown effect '{}'; closest: {}", e.effect_id, closest_effects(&e.effect_id, 3).join(", "))
    })?;
    let mut inst = instantiate(spec, uid);
    inst.enabled = e.enabled;
    let mut warnings = Vec::new();
    let numeric = |p: &&EffectParamSpec| {
        matches!(p.kind, EffectParamKind::Scalar | EffectParamKind::Slider | EffectParamKind::Angle)
    };
    for (name, value) in &e.params {
        let found = match name.parse::<usize>() {
            Ok(n) => spec.params.iter().filter(numeric).nth(n).and_then(|p| param_index(spec, &p.id)),
            Err(_) => param_index(spec, name),
        };
        match found.and_then(|i| Some((spec.params.get(i)?, inst.params.get_mut(i)?))) {
            Some((p, prop)) => apply_param(prop, p, value, &mut warnings),
            None => {
                let key = norm(name);
                let mut ids: Vec<&str> = spec.params.iter().map(|p| p.id.as_str()).collect();
                ids.sort_by_key(|id| distance(&key, &norm(id)));
                ids.truncate(3);
                warnings.push(format!("{}: unknown parameter '{name}'; closest: {}", spec.name, ids.join(", ")));
            }
        }
    }
    Ok((inst, warnings))
}

/// Finds a parameter of an instance with the same matching rules as [`build_effect`].
pub fn effect_param_mut<'a>(e: &'a mut EffectInstance, name: &str) -> Option<&'a mut Property> {
    let id = resolve_effect(&e.effect_id)
        .and_then(|spec| param_index(spec, name).and_then(|i| spec.params.get(i)))
        .map(|p| p.id.as_str());
    match id {
        Some(id) => e.params.iter_mut().find(|p| p.match_name == id),
        None => e.param_by_name_mut(name),
    }
}

/// Applies a preset's effects, expressions and keyframes (offset by `start`) to a layer.
pub fn apply_preset(l: &mut Layer, p: &AnimationPreset, start: f64, uid: &mut u64) {
    let start = if start.is_finite() { start } else { 0.0 };
    for (id, overrides) in &p.effects {
        let Some(spec) = resolve_effect(id) else { continue };
        let mut inst = instantiate(spec, uid);
        for (name, value) in overrides {
            if let Some(prop) = inst.param_by_name_mut(name) {
                prop.value = value.clone();
            }
        }
        l.effects.push(inst);
    }
    for (path, code) in &p.expressions {
        if let Some(prop) = l.property_by_path_mut(path) {
            prop.expression = Some(code.clone());
            prop.expression_enabled = true;
        }
    }
    for (path, keys) in &p.keyframes {
        let Some(prop) = l.property_by_path_mut(path) else { continue };
        // Preset positions are offsets from where the layer already is.
        let base = if path.eq_ignore_ascii_case("Transform.Position") { prop.eval_at(start).as_vec3() } else { None };
        for (dt, value) in keys {
            let value = match (&prop.value, value, base) {
                (PropValue::Vec3(_), PropValue::Vec2([dx, dy]), Some([x, y, z])) => PropValue::Vec3([x + dx, y + dy, z]),
                (PropValue::Vec3(cur), PropValue::Vec2([x, y]), None) => PropValue::Vec3([*x, *y, cur[2]]),
                _ => value.clone(),
            };
            let i = prop.add_keyframe(start + dt, value);
            prop.easy_ease(i);
        }
    }
}

fn to_json(value: &PropValue, p: Option<&EffectParamSpec>) -> Value {
    match value {
        PropValue::Scalar(v) => json!(v),
        PropValue::Vec2(v) => json!(v),
        PropValue::Vec3(v) => json!(v),
        PropValue::Color(v) => json!(v),
        PropValue::Bool(v) => json!(v),
        PropValue::Text(v) => json!(v),
        PropValue::LayerRef(v) => json!(v),
        PropValue::Enum(i) => usize::try_from(*i)
            .ok()
            .and_then(|n| p?.options.get(n))
            .map_or_else(|| json!(i), |o| json!(o)),
        other => serde_json::to_value(other).unwrap_or(Value::Null),
    }
}

/// Engine instance -> spec, listing only parameters that differ from defaults.
pub fn effect_to_spec(e: &EffectInstance) -> HfEffectSpec {
    let spec = resolve_effect(&e.effect_id);
    let mut params = BTreeMap::new();
    for prop in &e.params {
        let p = spec.and_then(|s| s.params.iter().find(|p| p.id == prop.match_name));
        let key = if prop.match_name.is_empty() { &prop.name } else { &prop.match_name };
        let expression = prop.expression.as_ref().filter(|_| prop.expression_enabled);
        let value = if let Some(code) = expression {
            json!({"expression": code, "value": to_json(&prop.value, p)})
        } else if !prop.keyframes.is_empty() {
            let mut previous = KeyInterp::Linear;
            prop.keyframes
                .iter()
                .map(|k| {
                    let easing = match previous {
                        KeyInterp::Linear => "linear",
                        KeyInterp::Hold => "hold",
                        _ => "power1.inOut",
                    };
                    previous = k.out_interp;
                    json!({"time": k.time, "value": to_json(&k.value, p), "easing": easing})
                })
                .collect()
        } else if p.is_some_and(|p| p.default == prop.value) {
            continue;
        } else {
            to_json(&prop.value, p)
        };
        params.insert(key.clone(), value);
    }
    HfEffectSpec {
        effect_id: e.effect_id.clone(),
        display_name: e.name.clone(),
        enabled: e.enabled,
        params,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlefx_engine::model::LayerKind;

    fn build(s: &str) -> (EffectInstance, Vec<String>) {
        let (specs, _) = parse_fx_shorthand(s);
        build_effect(&specs[0], &mut 1).unwrap()
    }

    fn value(e: &EffectInstance, id: &str) -> PropValue {
        e.params.iter().find(|p| p.match_name == id).unwrap().value.clone()
    }

    #[test]
    fn every_effect_resolves_and_builds() {
        for spec in effect_catalog() {
            let slug = effect_slug(spec);
            for name in [spec.id.clone(), spec.name.to_uppercase(), slug.clone(), slug.replace('-', "_")] {
                assert_eq!(resolve_effect(&name).map(|s| &s.id), Some(&spec.id), "{name}");
            }
            let (specs, warnings) = parse_fx_shorthand(&slug);
            assert!(warnings.is_empty());
            assert!(build_effect(&specs[0], &mut 1).is_ok());
        }
    }

    #[test]
    fn first_param_value_applies_for_every_effect() {
        for spec in effect_catalog() {
            let Some(p) = spec.params.first() else { continue };
            let (text, want) = match p.kind {
                EffectParamKind::Checkbox => ("true".to_string(), PropValue::Bool(true)),
                EffectParamKind::Popup => ("1".to_string(), PropValue::Enum(1)),
                EffectParamKind::Point2D => ("[3,4]".to_string(), PropValue::Vec2([3.0, 4.0])),
                EffectParamKind::Point3D => ("3 4 5".to_string(), PropValue::Vec3([3.0, 4.0, 5.0])),
                EffectParamKind::Color => ("#ff0000".to_string(), PropValue::Color([1.0, 0.0, 0.0, 1.0])),
                EffectParamKind::Text => ("'abc'".to_string(), PropValue::Text("abc".into())),
                EffectParamKind::LayerRef => ("7".to_string(), PropValue::LayerRef(Some(7))),
                EffectParamKind::Curves => continue,
                _ => {
                    let x = p.max.unwrap_or(2.0).min(p.min.map_or(1.0, |m| m + 1.0));
                    (x.to_string(), PropValue::Scalar(x))
                }
            };
            let (e, warnings) = build(&format!("{}({}={text})", effect_slug(spec), p.id));
            assert_eq!(value(&e, &p.id), want, "{}: {warnings:?}", spec.id);
        }
    }

    #[test]
    fn aliases_and_typos() {
        assert_eq!(resolve_effect("bloom").unwrap().id, "ec.stylize.glow");
        assert_eq!(resolve_effect("God-Rays").unwrap().id, "ec.generate.cclightrays");
        assert_eq!(resolve_effect("blur").unwrap().id, "ec.blur.gaussian");
        for (alias, id) in EFFECT_ALIASES {
            assert!(index().ids.contains_key(id), "{alias}");
        }
        assert!(resolve_effect("gausian-blur").is_none());
        assert_eq!(closest_effects("gausian-blur", 3)[0], "gaussian-blur");
    }

    #[test]
    fn shorthand_syntax() {
        let (s, w) = parse_fx_shorthand("glow(radius=24px, intensity=1.5); !blur(8) drop-shadow(color=rgba(255,0,0,0.5),distance=4)");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.len(), 3);
        assert!(!s[1].enabled);
        assert_eq!(s[1].params["blurriness"], json!(8.0));
        let (glow, _) = build_effect(&s[0], &mut 1).unwrap();
        assert_eq!(value(&glow, "glow_radius"), PropValue::Scalar(24.0));
        assert_eq!(value(&glow, "glow_intensity"), PropValue::Scalar(1.5));
        let (shadow, _) = build_effect(&s[2], &mut 1).unwrap();
        assert_eq!(value(&shadow, "shadow_color"), PropValue::Color([1.0, 0.0, 0.0, 0.5]));
    }

    #[test]
    fn positional_and_bad_values() {
        let (e, _) = build("glow(24, 1.5)");
        assert_eq!(value(&e, "glow_threshold"), PropValue::Scalar(24.0));
        assert_eq!(value(&e, "glow_radius"), PropValue::Scalar(1.5));
        let (_, w) = build("blur(blurriness=NaN, wibble=2)");
        assert_eq!(w.len(), 2, "{w:?}");
        parse_fx_shorthand("é(((( \"");
        assert!(color(&json!("#é1234")).is_none());
    }

    #[test]
    fn json_forms_and_round_trip() {
        let (s, w) = parse_effect_json(r#"[{"type":"blur","radius":12},{"id":"glow","enabled":false,"params":{"radius":{"expression":"wiggle(2,30)"}}}]"#).unwrap();
        assert!(w.is_empty(), "{w:?}");
        let (mut blur, _) = build_effect(&s[0], &mut 1).unwrap();
        assert_eq!(effect_to_spec(&blur).params, BTreeMap::from([("blurriness".to_string(), json!(12.0))]));
        assert!(effect_param_mut(&mut blur, "Blurriness").is_some());
        let (glow, _) = build_effect(&s[1], &mut 1).unwrap();
        let back = effect_to_spec(&glow);
        assert!(!back.enabled);
        assert_eq!(back.params["glow_radius"]["expression"], json!("wiggle(2,30)"));
        let (again, _) = parse_effect_json(&effects_to_json(std::slice::from_ref(&back))).unwrap();
        assert_eq!(again[0].params, back.params);
        assert!(parse_effect_json("[1]").is_err());
    }

    #[test]
    fn all_presets_apply() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 84);
        for p in &presets {
            let mut layer = Layer::new(1, "l", LayerKind::Null, 100, 100, 5.0);
            apply_preset(&mut layer, p, 1.0, &mut 10);
            assert_eq!(layer.effects.len(), p.effects.len(), "{}", p.id);
            assert_eq!(resolve_preset(&p.name).map(|r| &r.id), Some(&p.id));
        }
    }
}
