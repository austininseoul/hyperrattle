//! `data-composition-variables`, `data-variable-values`, `data-var-text`, `data-var-src`.
//!
//! Declarations are read from `<html>` and the composition root; `data-variable-values` from the
//! root's parent (its host) and then the root overlay them. Besides upstream's declaration array,
//! an object map `{"id": value}` / `{"id": {"default": value}}` is accepted.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::api::{DiagnosticSeverity, HfDiagnostic};
use crate::dom::{Dom, NodeId, NodeKind};

const DECLARATIONS: &str = "data-composition-variables";
const VALUES: &str = "data-variable-values";

fn warn(dom: &Dom, n: NodeId, code: &str, attribute: &str, message: String) -> HfDiagnostic {
    let span = dom.nodes.get(n).and_then(|node| match &node.kind {
        NodeKind::Element(e) => e
            .attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(attribute))
            .and_then(|a| a.value_span),
        _ => None,
    });
    HfDiagnostic {
        severity: DiagnosticSeverity::Warning,
        code: code.to_string(),
        message,
        element_id: Some(dom.element_key(n)),
        attribute: Some(attribute.to_string()),
        span,
    }
}

#[derive(Default)]
struct Declared {
    kind: Option<String>,
    options: Vec<String>,
}

/// Converts `value` to the declared type, or `None` when it cannot represent it.
fn coerce(kind: &str, value: &Value) -> Option<Value> {
    match (kind, value) {
        ("number", Value::Number(_)) | ("boolean", Value::Bool(_)) => Some(value.clone()),
        ("number", Value::String(s)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        ("boolean", Value::String(s)) => s.trim().parse::<bool>().ok().map(Value::Bool),
        ("string" | "color" | "enum", Value::String(_)) => Some(value.clone()),
        ("string" | "color" | "enum", Value::Number(_) | Value::Bool(_)) => {
            Some(Value::String(value_to_string(value)))
        }
        ("font", Value::String(_)) | ("image", Value::String(_)) => Some(value.clone()),
        ("font", Value::Object(o)) if o.get("name").is_some_and(Value::is_string) => {
            Some(value.clone())
        }
        ("image", Value::Object(o)) if o.get("url").is_some_and(Value::is_string) => {
            Some(value.clone())
        }
        ("number" | "boolean" | "string" | "color" | "enum" | "font" | "image", _) => None,
        _ => Some(value.clone()),
    }
}

/// Declared defaults overlaid with `data-variable-values`.
pub fn collect_variables(dom: &Dom, root: NodeId) -> (BTreeMap<String, Value>, Vec<HfDiagnostic>) {
    let mut values = BTreeMap::new();
    let mut declared: BTreeMap<String, Declared> = BTreeMap::new();
    let mut diagnostics = Vec::new();

    let html = dom.nodes.first().and_then(|document| {
        document
            .children
            .iter()
            .copied()
            .find(|&c| dom.tag(c) == "html")
    });
    for n in html.into_iter().filter(|&h| h != root).chain([root]) {
        let Some(raw) = dom.attr(n, DECLARATIONS).filter(|r| !r.trim().is_empty()) else {
            continue;
        };
        let mut invalid = |message: String| {
            diagnostics.push(warn(dom, n, "variables-invalid", DECLARATIONS, message));
        };
        match serde_json::from_str::<Value>(raw) {
            Ok(Value::Array(entries)) => {
                for entry in &entries {
                    let (Some(id), Some(default)) =
                        (entry.get("id").and_then(Value::as_str), entry.get("default"))
                    else {
                        invalid(format!("declaration without id and default: {entry}"));
                        continue;
                    };
                    let kind = entry.get("type").and_then(Value::as_str);
                    if kind.is_some_and(|k| coerce(k, default).as_ref() != Some(default)) {
                        invalid(format!("default of `{id}` does not match its type"));
                    }
                    let options = entry
                        .get("options")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|o| value_to_string(o.get("value").unwrap_or(o)))
                        .collect();
                    values.insert(id.to_string(), default.clone());
                    declared.insert(
                        id.to_string(),
                        Declared {
                            kind: kind.map(str::to_string),
                            options,
                        },
                    );
                }
            }
            Ok(Value::Object(map)) => {
                for (id, v) in map {
                    let v = v.get("default").cloned().unwrap_or(v);
                    values.insert(id, v);
                }
            }
            _ => invalid("expected a JSON array of declarations".to_string()),
        }
    }

    for n in dom.parent(root).into_iter().chain([root]) {
        let Some(raw) = dom.attr(n, VALUES).filter(|r| !r.trim().is_empty()) else {
            continue;
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
            let message = "expected a JSON object".to_string();
            diagnostics.push(warn(dom, n, "variable-values-invalid", VALUES, message));
            continue;
        };
        for (id, value) in map {
            let Some(declaration) = declared.get(&id) else {
                values.insert(id, value);
                continue;
            };
            let coerced = match &declaration.kind {
                Some(kind) => coerce(kind, &value),
                None => Some(value.clone()),
            };
            let Some(coerced) = coerced else {
                let message = format!("value {value} of `{id}` does not match its declared type");
                diagnostics.push(warn(dom, n, "variable-type", VALUES, message));
                continue;
            };
            if !declaration.options.is_empty()
                && !declaration.options.contains(&value_to_string(&coerced))
            {
                let message = format!("`{id}` value {value} is not a declared option");
                diagnostics.push(warn(dom, n, "variable-unknown-option", VALUES, message));
            }
            values.insert(id, coerced);
        }
    }
    (values, diagnostics)
}

/// Relative URLs, http(s), blob and `data:image/` only.
fn is_safe_url(url: &str) -> bool {
    let url: String = url.chars().filter(|&c| c > ' ').collect();
    let Some((scheme, _)) = url.split_once(':') else {
        return true;
    };
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    match scheme.to_ascii_lowercase().as_str() {
        _ if !is_scheme => true,
        "http" | "https" | "blob" => true,
        "data" => url.to_ascii_lowercase().starts_with("data:image/"),
        _ => false,
    }
}

/// Replaces the element's direct text, keeping element children.
fn set_own_text(dom: &mut Dom, n: NodeId, text: &str) {
    let children = dom.nodes.get(n).map(|node| node.children.clone());
    let children = children.unwrap_or_default();
    if !children.iter().any(|&c| dom.is_element(c)) {
        dom.set_text_content(n, text);
        return;
    }
    let mut written = false;
    for &c in &children {
        if let Some(node) = dom.nodes.get_mut(c)
            && let NodeKind::Text(t) = &mut node.kind
        {
            t.clear();
            if !written {
                t.push_str(text);
                written = true;
            }
        }
    }
    if !written {
        let node = dom.create_text(text);
        dom.insert_before(n, node, children.first().copied());
    }
}

/// Merges `--id: value` declarations into the element's inline style.
fn set_custom_properties(dom: &mut Dom, n: NodeId, vars: &BTreeMap<String, Value>) {
    let properties: Vec<(String, String)> = vars
        .iter()
        .filter(|(_, v)| !v.is_null() && !v.is_array())
        .filter(|(_, v)| !v.is_object() || v.get("name").is_some())
        .map(|(id, v)| {
            let mut value = value_to_string(v);
            value.retain(|c| !matches!(c, ';' | '{' | '}' | '<' | '>' | '\r' | '\n'));
            (format!("--{id}"), value)
        })
        .filter(|(name, value)| {
            !value.is_empty() && !name.contains([':', ';', ' ', '{', '}', '"', '\''])
        })
        .collect();
    if properties.is_empty() {
        return;
    }
    let mut style = String::new();
    for declaration in dom.attr(n, "style").unwrap_or("").split(';') {
        let name = declaration.split(':').next().unwrap_or("").trim();
        if !declaration.trim().is_empty() && !properties.iter().any(|(p, _)| p == name) {
            style.push_str(declaration.trim());
            style.push_str("; ");
        }
    }
    for (name, value) in &properties {
        style.push_str(&format!("{name}: {value}; "));
    }
    dom.set_attr(n, "style", style.trim_end());
}

/// Applies `data-var-text` / `data-var-src` (and other upstream `data-var-*` bindings) to the DOM.
pub fn apply_variables(dom: &mut Dom, root: NodeId, vars: &BTreeMap<String, Value>) {
    let mut scopes = vec![vars.clone()];
    let mut stack = vec![(root, 0usize)];
    let mut visited = 0usize;
    while let Some((n, mut scope)) = stack.pop() {
        visited += 1;
        if visited > dom.nodes.len() {
            break;
        }
        if !dom.is_element(n) && n != 0 {
            continue;
        }
        let composition = n == root || dom.has_attr(n, "data-composition-id");
        if n != root
            && composition
            && (dom.has_attr(n, DECLARATIONS)
                || dom.has_attr(n, VALUES)
                || dom.parent(n).is_some_and(|p| dom.has_attr(p, VALUES)))
        {
            let mut merged = scopes.get(scope).cloned().unwrap_or_default();
            merged.extend(collect_variables(dom, n).0);
            scope = scopes.len();
            scopes.push(merged);
        }
        let Some(values) = scopes.get(scope) else {
            continue;
        };
        if composition {
            set_custom_properties(dom, n, values);
        }
        let bound = |attribute: &str| {
            dom.attr(n, attribute)
                .and_then(|id| values.get(id.trim()))
        };
        let src = matches!(dom.tag(n), "img" | "video" | "audio" | "source")
            .then(|| bound("data-var-src"))
            .flatten()
            .and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)))
            .filter(|url| !url.is_empty() && is_safe_url(url))
            .map(str::to_string);
        let text = bound("data-var-text")
            .filter(|v| v.is_string() || v.is_number() || v.is_boolean())
            .map(value_to_string);
        if let Some(src) = src {
            dom.set_attr(n, "src", &src);
        }
        if let Some(text) = text {
            set_own_text(dom, n, &text);
        }
        if let Some(node) = dom.nodes.get(n) {
            stack.extend(node.children.iter().rev().map(|&c| (c, scope)));
        }
    }
}

/// CSS / display string of a variable value.
pub fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        // JavaScript prints integral floats without a fraction.
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => f.to_string(),
            _ => n.to_string(),
        },
        Value::Object(o) => o
            .get("name")
            .or_else(|| o.get("url"))
            .and_then(Value::as_str)
            .map_or_else(|| v.to_string(), str::to_string),
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HTML: &str = r##"<html data-composition-variables='[{"id":"title","type":"string","label":"T","default":"Hi"},{"id":"n","type":"number","label":"N","default":2},{"id":"accent","type":"color","label":"A","default":"#f00"},{"id":"pic","type":"image","label":"P","default":"a.png"}]'><body>
<div data-composition-id="m" style="color: red" data-variable-values='{"title":"Yo","n":"3","accent":{}}'><h1 data-var-text="title">old<b>keep</b></h1><p data-var-text="n">0</p><img data-var-src="pic" src="old.png"><iframe data-var-src="pic"></iframe><img id="x" data-var-src="title" src="old.png"></div></body></html>"##;

    fn root(dom: &Dom) -> NodeId {
        dom.query_selector(0, "div").unwrap_or(0)
    }

    #[test]
    fn overlay_and_coercion() {
        let dom = Dom::parse(HTML);
        let (vars, diags) = collect_variables(&dom, root(&dom));
        assert_eq!(vars.get("title"), Some(&json!("Yo")));
        assert_eq!(vars.get("n").map(value_to_string).as_deref(), Some("3"));
        assert_eq!(vars.get("accent"), Some(&json!("#f00")));
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "variable-type");
    }

    #[test]
    fn bindings_applied() {
        let mut dom = Dom::parse(HTML);
        let r = root(&dom);
        let (mut vars, _) = collect_variables(&dom, r);
        apply_variables(&mut dom, r, &vars);
        let html = dom.outer_html(r);
        assert!(html.contains("<h1 data-var-text=\"title\">Yo<b>keep</b></h1>"), "{html}");
        assert!(html.contains("--accent: #f00"), "{html}");
        assert!(html.contains("color: red"), "{html}");
        let images = dom.query_selector_all(r, "img");
        assert_eq!(dom.attr(images[0], "src"), Some("a.png"));
        let frame = dom.query_selector(r, "iframe").unwrap_or(0);
        assert_eq!(dom.attr(frame, "src"), None);
        vars.insert("pic".into(), json!("java\tscript:alert(1)"));
        apply_variables(&mut dom, r, &vars);
        assert_eq!(dom.attr(images[0], "src"), Some("a.png"));
    }
}
