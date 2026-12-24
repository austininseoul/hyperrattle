use std::collections::BTreeSet;

use hyperframes_bridge::api::{BridgeError, HfKeyframeSpec, HtmlPatchOp};
use serde_json::{Map, Value, json};

use super::dom::{Dom, Span, parse_decls};
use super::parse::{Context, TIME_EPS, decompose, parse_html, parse_rules, sort_keys, split_top, transform_fns, unique_id};

type Edits = Vec<(Span, String)>;

fn err(code: &str, message: impl Into<String>) -> BridgeError {
    BridgeError::new(code, message)
}

fn fmt(v: f64) -> Result<String, BridgeError> {
    if !v.is_finite() {
        return Err(err("invalid-value", "Number is not finite"));
    }
    Ok(format!("{}", (v * 1e4).round() / 1e4 + 0.0))
}

fn set_attr(dom: &Dom, n: usize, name: &str, value: Option<&str>, edits: &mut Edits) {
    let node = &dom.nodes[n];
    let old = node.attr(name);
    let Some(value) = value else {
        if let Some(a) = old {
            let before = &dom.html[..a.span.0];
            edits.push(((before.trim_end().len(), a.span.1), String::new()));
        }
        return;
    };
    let is_json = matches!(name, "data-vfx" | "data-keyframes" | "data-expressions");
    let quote = if is_json { '\'' } else { old.and_then(|a| a.quote).unwrap_or('"') };
    let text = value.replace('&', "&amp;").replace(quote, if quote == '"' { "&quot;" } else { "&#39;" });
    match old {
        Some(a) => match a.value_span {
            Some(span) if a.quote == Some(quote) => edits.push((span, text)),
            _ => edits.push((a.span, format!("{name}={quote}{text}{quote}"))),
        },
        None => {
            let at = node.attrs.last().map_or(node.name_end, |a| a.span.1);
            edits.push(((at, at), format!(" {name}={quote}{text}{quote}")));
        }
    }
}

fn covers(shorthand: &str, prop: &str) -> bool {
    match shorthand {
        "inset" => matches!(prop, "left" | "top" | "right" | "bottom"),
        "background" => prop == "background-color",
        "font" => prop.starts_with("font-") || prop == "line-height",
        _ => false,
    }
}

/// Edits individual declarations of the inline style; `None` removes the property.
fn set_style(dom: &Dom, n: usize, props: &[(&str, Option<String>)], edits: &mut Edits) {
    let attr = dom.nodes[n].attr("style");
    let quote = attr.and_then(|a| a.quote).unwrap_or('"');
    let mut raw = attr.and_then(|a| a.value_span).map_or("", |s| dom.slice(s)).to_owned();
    for (prop, value) in props {
        let text = value.as_ref().map(|v| {
            v.replace('&', "&amp;").replace(quote, if quote == '"' { "&quot;" } else { "&#39;" })
        });
        let decls = parse_decls(&raw, true);
        let last = decls.iter().rposition(|d| d.name == *prop);
        let hidden = last.is_some_and(|i| decls[i + 1..].iter().any(|d| covers(&d.name, prop)));
        if let (Some(text), Some(i), false) = (&text, last, hidden) {
            let span = decls[i].value_span;
            raw.replace_range(span.0..span.1, text);
            continue;
        }
        for d in decls.iter().rev().filter(|d| d.name == *prop) {
            let end = if raw[d.span.1..].starts_with(';') { d.span.1 + 1 } else { d.span.1 };
            let start = raw[..d.span.0].trim_end().len();
            raw.replace_range(start..end, "");
        }
        if let Some(text) = text {
            let head = raw.trim_end();
            let sep = if head.is_empty() { "" } else if head.ends_with(';') { " " } else { "; " };
            raw.push_str(&format!("{sep}{prop}: {text}"));
        }
    }
    match attr {
        _ if raw.trim().is_empty() => set_attr(dom, n, "style", None, edits),
        Some(a) if a.quote.is_some() && a.value_span.is_some() => edits.extend(a.value_span.map(|s| (s, raw))),
        Some(a) => edits.push((a.span, format!("style=\"{raw}\""))),
        None => {
            let at = dom.nodes[n].attrs.last().map_or(dom.nodes[n].name_end, |a| a.span.1);
            edits.push(((at, at), format!(" style=\"{raw}\"")));
        }
    }
}

fn array(dom: &Dom, n: usize, name: &str) -> Result<Vec<Value>, BridgeError> {
    let raw = dom.nodes[n].value(name).unwrap_or("[]");
    serde_json::from_str(raw).map_err(|e| err("invalid-json", format!("{name}: {e}")))
}

fn put_array(dom: &Dom, n: usize, name: &str, list: Vec<Value>, edits: &mut Edits) {
    let text = (!list.is_empty()).then(|| Value::Array(list).to_string());
    set_attr(dom, n, name, text.as_deref(), edits);
}

/// Replaces scale or rotation functions in a transform, leaving all others in place.
fn retransform(value: &str, names: &[&str], with: String) -> String {
    let mut with = Some(with);
    let mut out: Vec<String> = Vec::new();
    for (name, _, text) in transform_fns(value) {
        if names.contains(&name) {
            out.extend(with.take());
        } else {
            out.push(text.to_owned());
        }
    }
    out.extend(with);
    out.join(" ")
}

/// Rewrites `matrix()` as separate functions so that one component can be replaced.
fn expand_matrix(value: &str) -> String {
    let fns = transform_fns(value).into_iter().map(|(name, args, text)| match decompose(args) {
        Some((t, angle, s)) if name == "matrix" => {
            let r = |v: f64| (v * 1e4).round() / 1e4 + 0.0;
            format!("translate({}px, {}px) rotate({}deg) scale({}, {})", r(t[0]), r(t[1]), r(angle), r(s[0]), r(s[1]))
        }
        _ => text.to_owned(),
    });
    fns.collect::<Vec<_>>().join(" ")
}

/// The new `data-keyframes` list. `merged` is what the element currently animates, `own` the
/// keys already in the attribute, and `scripted` says whether GSAP also drives `property`.
fn edit_keys(
    mut merged: Vec<HfKeyframeSpec>, own: &[HfKeyframeSpec], property: &str, time: f64, new: Option<&HfKeyframeSpec>,
    scripted: bool,
) -> Result<Vec<HfKeyframeSpec>, BridgeError> {
    merged.retain(|k| k.property == property || own.iter().any(|o| o.property == k.property));
    let hit = |k: &HfKeyframeSpec| k.property == property && (k.time - time).abs() <= TIME_EPS;
    let removed = merged.iter().find(|k| hit(k)).cloned();
    merged.retain(|k| !hit(k));
    match (new, removed) {
        (Some(k), _) => merged.push(k.clone()),
        (None, None) => return Err(err("keyframe-not-found", format!("No {property} key at {time}"))),
        // Without any key the script animation would come back, so the last one stays as a hold.
        (None, Some(mut last)) if scripted && merged.iter().all(|k| k.property != property) => {
            last.easing = "hold".to_owned();
            merged.push(last);
        }
        (None, Some(_)) => {}
    }
    sort_keys(&mut merged);
    Ok(merged)
}

/// Edits only the bytes the op concerns; everything else in `html` survives byte-for-byte.
pub fn apply_patch_to_html(html: &str, op: &HtmlPatchOp) -> Result<String, BridgeError> {
    let dom = Dom::parse(html);
    let cx = Context::new(&dom).ok_or_else(|| err("missing-root", "No element with data-composition-id"))?;
    let find = |id: &str| {
        let hit = cx.layers.iter().find(|l| l.1 == id);
        let hit = hit.or_else(|| cx.layers.iter().find(|l| dom.nodes[l.0].value("data-hf-id") == Some(id)));
        hit.map(|l| l.0).ok_or_else(|| err("element-not-found", format!("No element \"{id}\"")))
    };
    let mut edits: Edits = Vec::new();
    let e = &mut edits;
    match op {
        HtmlPatchOp::SetTiming { element_id, start, duration, track_index } => {
            let n = find(element_id)?;
            for (name, v) in [("data-start", start), ("data-duration", duration)] {
                if let Some(v) = v {
                    set_attr(&dom, n, name, Some(&fmt(*v)?), e);
                }
            }
            if let Some(v) = track_index {
                set_attr(&dom, n, "data-track-index", Some(&v.to_string()), e);
            }
        }
        HtmlPatchOp::SetTransform { element_id, x, y, width, height, rotation, scale_x, scale_y, opacity } => {
            let n = find(element_id)?;
            let css = cx.computed(n);
            let l = cx.layout(n, &css);
            let mut props = Vec::new();
            let sizes = [width.unwrap_or(l.width), height.unwrap_or(l.height)];
            for (i, (name, v)) in [("left", x), ("top", y)].into_iter().enumerate() {
                if let Some(v) = v {
                    props.push((name, Some(format!("{}px", fmt(v - l.px[i] - l.pct[i] * sizes[i])?))));
                }
            }
            for (name, v) in [("width", width), ("height", height)] {
                if let Some(v) = v {
                    props.push((name, Some(format!("{}px", fmt(*v)?))));
                }
            }
            if let Some(v) = opacity {
                props.push(("opacity", Some(fmt(*v)?)));
            }
            let mut transform = css.get("transform").cloned().unwrap_or_default();
            if (rotation.is_some() || scale_x.is_some() || scale_y.is_some()) && transform.contains("matrix(") {
                transform = expand_matrix(&transform);
            }
            if let Some(v) = rotation {
                transform = retransform(&transform, &["rotate", "rotateZ"], format!("rotate({}deg)", fmt(*v)?));
            }
            if scale_x.is_some() || scale_y.is_some() {
                let old = l.scale.unwrap_or([1.0; 2]);
                let (sx, sy) = (fmt(scale_x.unwrap_or(old[0]))?, fmt(scale_y.unwrap_or(old[1]))?);
                let text = if sx == sy { format!("scale({sx})") } else { format!("scale({sx}, {sy})") };
                transform = retransform(&transform, &["scale", "scaleX", "scaleY"], text);
            }
            if rotation.is_some() || scale_x.is_some() || scale_y.is_some() {
                props.push(("transform", Some(transform)));
            }
            if !props.is_empty() {
                set_style(&dom, n, &props, e);
            }
        }
        HtmlPatchOp::SetText { element_id, text } => {
            let n = find(element_id)?;
            let node = &dom.nodes[n];
            if node.is_void() {
                return Err(err("not-editable", format!("<{}> has no text", node.tag)));
            }
            let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\n', "<br>");
            if node.self_closing {
                let head = dom.slice(node.open).trim_end_matches("/>").trim_end();
                e.push((node.open, format!("{head}>{text}</{}>", node.tag)));
            } else {
                e.push((node.inner, text));
            }
        }
        HtmlPatchOp::SetStyle { element_id, property, value } => {
            let n = find(element_id).or_else(|x| {
                let root = &dom.nodes[cx.root];
                let hit = root.value("id") == Some(element_id) || root.value("data-composition-id") == Some(element_id);
                if hit { Ok(cx.root) } else { Err(x) }
            })?;
            if property.is_empty() || !property.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                return Err(err("invalid-value", "Invalid property name"));
            }
            let value = value.trim();
            if property.starts_with("data-") {
                set_attr(&dom, n, property, (!value.is_empty()).then_some(value), e);
            } else {
                if !value.is_empty() && split_top(value, |c| c == ';') != [value] {
                    return Err(err("invalid-value", "CSS value contains ';'"));
                }
                let mut props = vec![(property.as_str(), (!value.is_empty()).then(|| value.to_owned()))];
                if property == "background" {
                    props.push(("background-color", None));
                }
                set_style(&dom, n, &props, e);
            }
        }
        HtmlPatchOp::SetBlendMode { element_id, blend_mode } => {
            if blend_mode.is_empty() || !blend_mode.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(err("invalid-value", "Invalid blend mode"));
            }
            set_style(&dom, find(element_id)?, &[("mix-blend-mode", Some(blend_mode.clone()))], e);
        }
        HtmlPatchOp::AddEffect { element_id, effect } => {
            let n = find(element_id)?;
            let mut list = array(&dom, n, "data-vfx")?;
            list.push(json!(effect));
            put_array(&dom, n, "data-vfx", list, e);
        }
        HtmlPatchOp::UpdateEffectParam { element_id, effect_index, param, value } => {
            let n = find(element_id)?;
            let mut list = array(&dom, n, "data-vfx")?;
            let fx = list.get_mut(*effect_index).and_then(Value::as_object_mut);
            let fx = fx.ok_or_else(|| err("effect-not-found", format!("No effect {effect_index}")))?;
            let params = fx.entry("params").or_insert_with(|| json!({}));
            if !params.is_object() {
                *params = json!({});
            }
            if let Some(p) = params.as_object_mut() {
                p.insert(param.clone(), value.clone());
            }
            put_array(&dom, n, "data-vfx", list, e);
        }
        HtmlPatchOp::RemoveEffect { element_id, effect_index } => {
            let n = find(element_id)?;
            let mut list = array(&dom, n, "data-vfx")?;
            if *effect_index >= list.len() {
                return Err(err("effect-not-found", format!("No effect {effect_index}")));
            }
            list.remove(*effect_index);
            put_array(&dom, n, "data-vfx", list, e);
            // Keyframes address effects by index, so later ones shift down.
            if dom.nodes[n].attr("data-keyframes").is_some() {
                let mut keys = array(&dom, n, "data-keyframes")?;
                keys.retain_mut(|k| {
                    let path = k["property"].as_str().and_then(|p| p.strip_prefix("vfx.")?.split_once('.'));
                    let Some((i, rest)) = path.and_then(|(i, r)| Some((i.parse::<usize>().ok()?, r.to_owned()))) else { return true };
                    if i > *effect_index {
                        k["property"] = json!(format!("vfx.{}.{rest}", i - 1));
                    }
                    i != *effect_index
                });
                put_array(&dom, n, "data-keyframes", keys, e);
            }
        }
        HtmlPatchOp::AddKeyframe { element_id, .. } | HtmlPatchOp::RemoveKeyframe { element_id, .. } => {
            let n = find(element_id)?;
            let own: Vec<HfKeyframeSpec> = serde_json::from_value(Value::Array(array(&dom, n, "data-keyframes")?))
                .map_err(|x| err("invalid-json", format!("data-keyframes: {x}")))?;
            let (property, time, new) = match op {
                HtmlPatchOp::AddKeyframe { keyframe: k, .. } => (&k.property, k.time, Some(k)),
                HtmlPatchOp::RemoveKeyframe { property, time, .. } => (property, *time, None),
                _ => return Ok(html.to_owned()),
            };
            fmt(time)?;
            // The parsed keys already include script keys, which is what materialises them.
            let start = dom.nodes[n].span.0;
            let keys_of = |html: &str| -> Result<Vec<HfKeyframeSpec>, BridgeError> {
                let doc = parse_html(html)?;
                Ok(doc.elements.into_iter().find(|x| x.html_span.0 == start).map(|x| x.keyframes).unwrap_or_default())
            };
            let scripted = new.is_none() && {
                let mut strip = Vec::new();
                set_attr(&dom, n, "data-keyframes", None, &mut strip);
                keys_of(&splice(html, strip))?.iter().any(|k| k.property == *property)
            };
            let keys = edit_keys(keys_of(html)?, &own, property, time, new, scripted)?;
            put_array(&dom, n, "data-keyframes", keys.iter().map(|k| json!(k)).collect(), e);
        }
        HtmlPatchOp::SetExpression { element_id, property, expression } => {
            let n = find(element_id)?;
            let raw = dom.nodes[n].value("data-expressions").unwrap_or("{}");
            let mut map: Map<String, Value> = serde_json::from_str(raw).map_err(|x| err("invalid-json", x.to_string()))?;
            match expression {
                Some(x) => map.insert(property.clone(), json!(x)),
                None => map.remove(property),
            };
            let text = (!map.is_empty()).then(|| Value::Object(map).to_string());
            set_attr(&dom, n, "data-expressions", text.as_deref(), e);
        }
        HtmlPatchOp::AddElement { html_snippet } => {
            let snippet = html_snippet.trim();
            let part = Dom::parse(snippet);
            let first = part.children(0).find(|&i| !part.nodes[i].tag.is_empty());
            let first = first.ok_or_else(|| err("invalid-snippet", "Snippet has no element"))?;
            let ids = dom.elements().filter_map(|(_, n)| n.value("id").map(str::to_owned));
            let taken: BTreeSet<String> = ids.chain(cx.layers.iter().map(|l| l.1.clone())).collect();
            let own = part.nodes[first].value("id").filter(|v| !v.is_empty());
            let after = part.nodes[first].value("data-insert-after").and_then(|id| find(id).ok());
            let mut own_edits = Vec::new();
            set_attr(&part, first, "data-insert-after", None, &mut own_edits);
            if own.is_none_or(|id| taken.contains(id)) {
                let id = unique_id(own.unwrap_or(&part.nodes[first].tag), &taken);
                set_attr(&part, first, "id", Some(&id), &mut own_edits);
            }
            let snippet = splice(snippet, own_edits);
            let at = dom.nodes[cx.root].inner.1;
            let line = html[..at].rfind('\n').map_or(0, |i| i + 1);
            let indent_of = |pos: usize| {
                let l = &html[html[..pos].rfind('\n').map_or(0, |i| i + 1)..pos];
                l[..l.len() - l.trim_start().len()].to_owned()
            };
            if let Some(target) = after {
                let node = &dom.nodes[target];
                let end = node.span.1;
                // An implied end tag must be written out, or the new element would nest inside.
                let open_ended = !node.self_closing && !node.is_void() && node.inner.1 == end;
                let close = if open_ended { format!("</{}>", node.tag) } else { String::new() };
                let head = &html[html[..node.span.0].rfind('\n').map_or(0, |i| i + 1)..node.span.0];
                let gap = if head.trim().is_empty() { format!("\n{head}") } else { String::new() };
                e.push(((end, end), format!("{close}{gap}{snippet}")));
            } else if line > 0 && html[line..at].trim().is_empty() {
                let indent = cx.layers.last().map_or_else(|| format!("{}  ", &html[line..at]), |l| indent_of(dom.nodes[l.0].span.0));
                e.push(((line, line), format!("{indent}{snippet}\n")));
            } else {
                e.push(((at, at), snippet));
            }
        }
        HtmlPatchOp::DeleteElement { element_id } => {
            let (mut a, mut b) = dom.nodes[find(element_id)?].span;
            let line = html[..a].rfind('\n').map_or(0, |i| i + 1);
            let rest = &html[b..];
            if let Some(nl) = rest.find('\n').filter(|&i| rest[..i].trim().is_empty() && html[line..a].trim().is_empty()) {
                (a, b) = (line, b + nl + 1);
            }
            e.push(((a, b), String::new()));
        }
        HtmlPatchOp::SetVariable { name, value } => {
            let name = format!("--{}", name.trim_start_matches("--"));
            if value.contains(['<', '{', '}', ';']) || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) {
                return Err(err("invalid-value", "Invalid variable"));
            }
            let (mut body, mut found) = (None, None);
            for (_, s) in dom.elements().filter(|(_, n)| n.tag == "style") {
                let css = dom.slice(s.inner);
                for (_, r) in parse_rules(css).into_iter().filter(|r| split_top(&r.0, |c| c == ',').contains(&":root")) {
                    let base = s.inner.0 + r.0;
                    body = Some(base);
                    if let Some(d) = parse_decls(&css[r.0..r.1], false).into_iter().rfind(|d| d.name == name) {
                        found = Some((base + d.value_span.0, base + d.value_span.1));
                    }
                }
            }
            match (found, body) {
                (Some(span), _) => e.push((span, value.clone())),
                (None, Some(at)) => e.push(((at, at), format!(" {name}: {value};"))),
                (None, None) => {
                    let at = dom.nodes[cx.root].span.0;
                    e.push(((at, at), format!("<style>:root {{ {name}: {value}; }}</style>\n")));
                }
            }
        }
        HtmlPatchOp::SetCompositionMeta { width, height, fps, duration } => {
            let inline = dom.nodes[cx.root].value("style").map(|s| parse_decls(s, false)).unwrap_or_default();
            let mut props = Vec::new();
            for (name, new, old) in [("width", width, cx.comp.0), ("height", height, cx.comp.1)] {
                let current = inline.iter().rfind(|d| d.name == name);
                let matches = current.and_then(|d| d.value.strip_suffix("px")?.trim().parse::<f64>().ok()) == Some(old);
                if let (Some(v), true) = (new, matches) {
                    props.push((name, Some(format!("{v}px"))));
                }
            }
            if !props.is_empty() {
                set_style(&dom, cx.root, &props, e);
            }
            let sizes = [("data-width", width.map(f64::from)), ("data-height", height.map(f64::from))];
            for (name, v) in sizes.into_iter().chain([("data-fps", *fps), ("data-duration", *duration)]) {
                if let Some(v) = v {
                    set_attr(&dom, cx.root, name, Some(&fmt(v)?), e);
                }
            }
        }
    }
    Ok(splice(html, edits))
}

fn splice(html: &str, mut edits: Edits) -> String {
    edits.sort_by_key(|e| e.0);
    let (mut out, mut at) = (String::with_capacity(html.len() + 64), 0);
    for ((from, to), text) in edits {
        out.push_str(&html[at..from.max(at)]);
        out.push_str(&text);
        at = to.max(at);
    }
    out.push_str(&html[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "<div data-composition-id='m' data-width=100 data-height=100 data-duration=5>\n  <p id='a' style='left:1px;transform:translate(5px,0) rotate(3deg)'>日本</p>\n  <!-- é -->\n</div>\n";

    fn patch(html: &str, op: Value) -> String {
        apply_patch_to_html(html, &serde_json::from_value(op).unwrap()).unwrap()
    }

    #[test]
    fn edits_are_local_and_round_trip() {
        let out = patch(DOC, json!({"op":"set_transform","element_id":"a","x":20.0,"rotation":9.0}));
        assert_eq!(out, DOC.replace("left:1px", "left:15px").replace("(5px,0) rotate(3deg)", "(5px,0) rotate(9deg)"));
        assert_eq!(parse_html(&out).unwrap().elements[0].rect.x, 20.0);
        let out = patch(DOC, json!({"op":"set_text","element_id":"a","text":"é<\nb"}));
        assert_eq!(parse_html(&out).unwrap().elements[0].text.as_deref(), Some("é<\nb"));
        let added = patch(DOC, json!({"op":"add_element","html_snippet":"<p id=\"a\">x</p>"}));
        assert!(added.contains("\n  <p id=\"a-1\">x</p>\n</div>"));
        assert_eq!(patch(&added, json!({"op":"delete_element","element_id":"a-1"})), DOC);
    }

    #[test]
    fn json_attributes_escape_and_index_check() {
        let fx = json!({"op":"add_effect","element_id":"a","effect":{"effect_id":"x","params":{"t":"it's & <"}}});
        let out = patch(DOC, fx);
        assert!(out.contains("it&#39;s &amp; <"));
        assert_eq!(parse_html(&out).unwrap().elements[0].vfx_effects[0].params["t"], "it's & <");
        assert_eq!(patch(&out, json!({"op":"remove_effect","element_id":"a","effect_index":0})), DOC);
        let op = HtmlPatchOp::RemoveEffect { element_id: "a".into(), effect_index: 0 };
        assert_eq!(apply_patch_to_html(DOC, &op).unwrap_err().code, "effect-not-found");
        let op = HtmlPatchOp::DeleteElement { element_id: "zz".into() };
        assert_eq!(apply_patch_to_html(DOC, &op).unwrap_err().code, "element-not-found");
    }

    #[test]
    fn truncated_documents_never_panic() {
        for (i, _) in DOC.char_indices() {
            let _ = parse_html(&DOC[..i]);
            let _ = apply_patch_to_html(&DOC[..i], &HtmlPatchOp::DeleteElement { element_id: "a".into() });
        }
    }
}

#[cfg(test)]
mod op_tests {
    use super::*;
    use hyperframes_bridge::api::CompositionDocument;

    const RICH: &str = "<style>:root { --c: #ff0000; }\n/* é */ .t { color: var(--c) }</style>\n<div id='root' data-composition-id='m' data-width='100' data-height='80' data-duration='5' data-fps='30' style='width: 100px; height:50px'>\n  <p id='a' class='t' data-start='1' style='left:1px; opacity:.5'>日本 &amp;</p>\n  <div id=b data-vfx='[{\"effect_id\":\"x\",\"params\":{\"r\":1}}]' data-keyframes='[{\"property\":\"x\",\"time\":2,\"value\":5},{\"property\":\"vfx.0.r\",\"time\":1,\"value\":2}]' data-expressions='{\"scale\":\"1\"}' style='transform: matrix(0,2,-2,0,3,4)'><img src='é.png'></div>\n  <video id=v><source src='m.mp4'></video>\n</div>\n";

    fn ops() -> Vec<Value> {
        vec![
            json!({"op":"set_timing","element_id":"a","start":2.0,"duration":1.5,"track_index":3}),
            json!({"op":"set_transform","element_id":"b","x":1.0,"y":2.0,"width":3.0,"rotation":4.0,"scale_x":2.0,"opacity":0.5}),
            json!({"op":"set_text","element_id":"a","text":"é"}),
            json!({"op":"set_style","element_id":"a","property":"color","value":"red"}),
            json!({"op":"set_style","element_id":"a","property":"data-name","value":"N"}),
            json!({"op":"set_blend_mode","element_id":"a","blend_mode":"screen"}),
            json!({"op":"add_effect","element_id":"v","effect":{"effect_id":"x"}}),
            json!({"op":"update_effect_param","element_id":"b","effect_index":0,"param":"r","value":7}),
            json!({"op":"remove_effect","element_id":"b","effect_index":0}),
            json!({"op":"add_keyframe","element_id":"b","keyframe":{"property":"x","time":1.0,"value":9}}),
            json!({"op":"remove_keyframe","element_id":"b","property":"x","time":2.0}),
            json!({"op":"set_expression","element_id":"b","property":"rotation","expression":"time"}),
            json!({"op":"add_element","html_snippet":"<p data-insert-after=\"a\" id=\"a\">é</p>"}),
            json!({"op":"delete_element","element_id":"a"}),
            json!({"op":"set_variable","name":"c","value":"#00ff00"}),
            json!({"op":"set_composition_meta","width":200,"height":90,"fps":24.0,"duration":8.0}),
        ]
    }

    fn apply(html: &str, op: Value) -> (String, CompositionDocument) {
        let out = apply_patch_to_html(html, &serde_json::from_value(op).unwrap()).unwrap();
        let doc = parse_html(&out).unwrap();
        (out, doc)
    }

    /// Applies `op` and checks that the output is exactly `RICH` with the given replacements.
    fn check(op: Value, swaps: &[(&str, &str)]) -> CompositionDocument {
        let (out, doc) = apply(RICH, op);
        let expected = swaps.iter().fold(RICH.to_owned(), |s, (a, b)| s.replacen(a, b, 1));
        assert_eq!(out, expected);
        doc
    }

    #[test]
    fn timing_style_and_blend() {
        let ops = ops();
        let doc = check(ops[0].clone(), &[("data-start='1' style='left:1px; opacity:.5'", "data-start='2' style='left:1px; opacity:.5' data-duration=\"1.5\" data-track-index=\"3\"")]);
        assert_eq!((doc.elements[0].start, doc.elements[0].duration, doc.elements[0].track_index), (2.0, 1.5, 3));
        let doc = check(ops[3].clone(), &[("opacity:.5", "opacity:.5; color: red")]);
        assert_eq!(doc.elements[0].style.color.as_deref(), Some("red"));
        let doc = check(ops[4].clone(), &[("opacity:.5'", "opacity:.5' data-name=\"N\"")]);
        assert_eq!(doc.elements[0].name, "N");
        check(json!({"op":"set_style","element_id":"a","property":"opacity","value":""}), &[("; opacity:.5", ";")]);
        check(json!({"op":"set_style","element_id":"a","property":"data-start","value":""}), &[(" data-start='1'", "")]);
        let doc = check(ops[5].clone(), &[("opacity:.5", "opacity:.5; mix-blend-mode: screen")]);
        assert_eq!(doc.elements[0].style.blend_mode.as_deref(), Some("screen"));
    }

    #[test]
    fn effects_keyframes_and_expressions() {
        let ops = ops();
        let doc = check(ops[7].clone(), &[("\"r\":1}", "\"r\":7}")]);
        assert_eq!(doc.elements[1].vfx_effects[0].params["r"], 7);
        let (_, doc) = apply(RICH, ops[8].clone());
        assert!(doc.elements[1].vfx_effects.is_empty());
        assert_eq!(doc.elements[1].keyframes.iter().map(|k| k.property.as_str()).collect::<Vec<_>>(), ["x"]);
        let two = RICH.replace("\"r\":1}}]", "\"r\":1}},{\"effect_id\":\"y\"}]").replace("vfx.0.r", "vfx.1.r");
        let (_, doc) = apply(&two, ops[8].clone());
        assert!(doc.elements[1].keyframes.iter().any(|k| k.property == "vfx.0.r"));
        let times = |d: &CompositionDocument| {
            d.elements[1].keyframes.iter().filter(|k| k.property == "x").map(|k| (k.time, k.value.clone())).collect::<Vec<_>>()
        };
        let (out, doc) = apply(RICH, ops[9].clone());
        assert_eq!(times(&doc), [(1.0, json!(9)), (2.0, json!(5))]);
        assert_eq!(out.split("data-keyframes").next(), RICH.split("data-keyframes").next());
        assert_eq!(out.split("data-expressions").nth(1), RICH.split("data-expressions").nth(1));
        let (_, doc) = apply(&out, json!({"op":"add_keyframe","element_id":"b","keyframe":{"property":"x","time":2.0,"value":6}}));
        assert_eq!(times(&doc), [(1.0, json!(9)), (2.0, json!(6))]);
        assert!(times(&apply(RICH, ops[10].clone()).1).is_empty());
        let (out, doc) = apply(RICH, ops[11].clone());
        assert_eq!(doc.elements[1].expressions["rotation"], "time");
        let (back, _) = apply(&out, json!({"op":"set_expression","element_id":"b","property":"rotation","expression":null}));
        assert_eq!(back, RICH);
    }

    #[test]
    fn script_driven_keys_are_materialised_and_never_resurrected() {
        let key = |time, value| HfKeyframeSpec { property: "x".into(), time, value: json!(value), easing: String::new() };
        let script = vec![key(0.0, 1), key(1.0, 2)];
        let added = edit_keys(script.clone(), &[], "x", 2.0, Some(&key(2.0, 3)), false).unwrap();
        assert_eq!(added.len(), 3);
        let one = edit_keys(script, &[], "x", 0.0, None, true).unwrap();
        let held = edit_keys(one.clone(), &one, "x", 1.0, None, true).unwrap();
        assert_eq!((held.len(), held[0].easing.as_str(), &held[0].value), (1, "hold", &json!(2)));
        assert!(edit_keys(one.clone(), &one, "x", 1.0, None, false).unwrap().is_empty());
    }

    #[test]
    fn insert_variables_and_meta() {
        let ops = ops();
        let doc = check(ops[12].clone(), &[("&amp;</p>", "&amp;</p>\n  <p id=\"a-1\">é</p>")]);
        assert_eq!(doc.elements[1].id, "a-1");
        let (_, doc) = apply(RICH, json!({"op":"add_element","html_snippet":"<p id='z' data-insert-after='nope'>z</p>"}));
        assert_eq!(doc.elements.last().unwrap().id, "z");
        assert!(!doc.raw_html.contains("insert-after"));
        let doc = check(ops[14].clone(), &[("#ff0000", "#00ff00")]);
        assert_eq!(doc.elements[0].style.color.as_deref(), Some("#00ff00"));
        let doc = check(json!({"op":"set_variable","name":"--n","value":"2px"}), &[(":root {", ":root { --n: 2px;")]);
        assert_eq!(doc.variables["--n"], "2px");
        // Inline height differs from the old composition height, so only width follows.
        let doc = check(ops[15].clone(), &[
            ("data-width='100'", "data-width='200'"), ("data-height='80'", "data-height='90'"),
            ("data-duration='5'", "data-duration='8'"), ("data-fps='30'", "data-fps='24'"), ("width: 100px", "width: 200px"),
        ]);
        assert_eq!((doc.width, doc.height, doc.fps, doc.duration), (200, 90, 24.0, 8.0));
    }

    #[test]
    fn media_units_and_matrix() {
        let doc = parse_html(RICH).unwrap();
        let (b, v) = (&doc.elements[1], &doc.elements[2]);
        assert_eq!((b.kind, b.src.as_deref()), (hyperframes_bridge::api::HfElementKind::Image, Some("é.png")));
        assert_eq!(v.src.as_deref(), Some("m.mp4"));
        assert_eq!((b.style.rotation, b.style.scale_x, b.style.scale_y), (Some(90.0), Some(2.0), Some(2.0)));
        let (out, doc) = apply(RICH, json!({"op":"set_transform","element_id":"b","rotation":0.0}));
        assert!(out.contains("translate(3px, 4px) rotate(0deg) scale(2, 2)"));
        assert_eq!(doc.elements[1].style.scale_x, Some(2.0));
        let html = "<div data-composition-id=m data-width=200 data-height=100 data-duration=1><i id=u style='left:calc(50% - (2 * 5px));top:10vh;width:calc(10vw / 2 + 1rem);height:calc(1px / 0)'></i></div>";
        let r = &parse_html(html).unwrap().elements[0].rect;
        assert_eq!((r.x, r.y, r.width), (90.0, 10.0, 26.0));
        let deep = html.replace("10vh", &format!("{}1px", "(".repeat(100_000)));
        assert!(parse_html(&deep).is_ok());
    }

    #[test]
    fn cascade_inset_and_font() {
        let html = "<style>p{color:red;left:1px} .k{color:lime} #i{color:blue} p.k{left:2px !important}</style><div data-composition-id=m data-width=100 data-height=100 data-duration=1><p id=i class=k style='left:9px;font:italic bold 20px/2 A, B'>t</p><div id=j style='inset:10px 20px'></div></div>";
        let doc = parse_html(html).unwrap();
        let p = &doc.elements[0];
        assert_eq!((p.style.color.as_deref(), p.rect.x), (Some("blue"), 2.0));
        assert_eq!((p.style.font_size, p.style.font_weight, p.style.font_family.as_deref()), (Some(20.0), Some(700), Some("A, B")));
        let r = &doc.elements[1].rect;
        assert_eq!((r.x, r.y, r.width, r.height), (20.0, 10.0, 60.0, 80.0));
    }

    #[test]
    fn every_lint_code() {
        let bad = "<div data-composition-id=m><p>t</p><p id=d>t</p><p id=d>t</p><img id=g data-start=9><div id=n data-composition-src=x data-duration=1></div><p id=j data-vfx='[' data-keyframes='{' data-expressions='['>t</p><p id=k data-vfx='[{\"effect_id\":\"nope\"}]'>t</p></div>";
        let codes: BTreeSet<String> = super::super::parse::lint_html(bad).into_iter().map(|d| d.code).collect();
        for code in ["missing-dimensions", "missing-duration", "missing-id", "duplicate-id", "element-past-end",
            "nested-composition", "invalid-vfx-json", "invalid-keyframes-json", "invalid-expressions-json", "unknown-effect"] {
            assert!(codes.contains(code), "{code}: {codes:?}");
        }
        assert_eq!(super::super::parse::lint_html("")[0].code, "empty-html");
        assert_eq!(super::super::parse::lint_html("<p>")[0].code, "missing-root");
    }

    #[test]
    fn every_op_on_every_truncation() {
        let ops: Vec<HtmlPatchOp> = ops().into_iter().map(|o| serde_json::from_value(o).unwrap()).collect();
        for (i, _) in RICH.char_indices().chain([(RICH.len(), ' ')]) {
            let _ = parse_html(&RICH[..i]);
            for op in &ops {
                if let Ok(out) = apply_patch_to_html(&RICH[..i], op) {
                    let _ = parse_html(&out);
                }
            }
        }
    }
}
