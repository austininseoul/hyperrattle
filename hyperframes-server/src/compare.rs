//! Tells whether written HTML holds everything a changed project holds.

use std::collections::HashMap;

use hyperframes_bridge::CompositionDocument;
use rattlefx_engine::model::Project;
use serde_json::Value;

/// HTML stores numbers as short decimals.
const TOLERANCE: f64 = 1e-6;

/// Compares `project` with `compiled`, which the bridge made from `doc`.
///
/// Compiling assigns new ids, so ids only have to correspond one to one.
pub fn is_saved(project: &Project, doc: &CompositionDocument, compiled: &Project) -> bool {
    if project == compiled {
        return true;
    }
    let (Ok(a), Ok(b)) = (serde_json::to_value(project), serde_json::to_value(compiled)) else { return false };
    Matcher { doc, forward: HashMap::new(), back: HashMap::new() }.same("", &a, &b)
}

struct Matcher<'a> {
    doc: &'a CompositionDocument,
    forward: HashMap<u64, u64>,
    back: HashMap<u64, u64>,
}

impl Matcher<'_> {
    fn same(&mut self, key: &str, a: &Value, b: &Value) -> bool {
        match (a, b) {
            // Bookkeeping that is no part of the composition.
            _ if matches!(key, "next_uid" | "file_path") => true,
            (Value::Object(a), Value::Object(b)) => {
                // Uids of properties are numbered apart from those of layers, and nothing refers to them.
                let is_layer = a.contains_key("parent_id");
                a.len() == b.len()
                    && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| (k == "uid" && !is_layer) || self.same(k, a, b)))
            }
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.same(key, a, b))
            }
            (Value::Number(x), Value::Number(y)) => match (x.as_u64(), y.as_u64()) {
                (Some(x), Some(y)) if is_id(key) => {
                    *self.forward.entry(x).or_insert(y) == y && *self.back.entry(y).or_insert(x) == x
                }
                _ => close(x.as_f64(), y.as_f64()),
            },
            (Value::String(x), Value::String(y)) => x == y || (key == "comment" && x.is_empty() && self.names_element(y)),
            _ => a == b,
        }
    }

    /// A bridge may keep the id of the element in the layer's comment.
    fn names_element(&self, comment: &str) -> bool {
        self.doc.elements.iter().flat_map(|e| [&e.id, &e.hf_id]).any(|id| !id.is_empty() && comment.ends_with(id.as_str()))
    }
}

fn is_id(key: &str) -> bool {
    // Numbers in `children` are the items of a folder.
    matches!(key, "id" | "uid" | "LayerRef" | "children") || key.ends_with("_id") || key.ends_with("_uid")
}

fn close(a: Option<f64>, b: Option<f64>) -> bool {
    a.zip(b).is_some_and(|(a, b)| (a - b).abs() <= TOLERANCE * a.abs().max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyperframes_bridge::parse_html;
    use rattlefx_engine::session::StudioSession;
    use serde_json::json;

    fn project(first_uid: u64, name: &str) -> Result<Project, String> {
        let mut session = StudioSession::new();
        session.project = Project::new("main");
        session.project.next_uid = first_uid;
        session.dispatch("comp.new", json!({ "name": "main" }))?;
        session.dispatch("layer.newSolid", json!({ "name": name }))?;
        Ok(session.project)
    }

    #[test]
    fn only_ids_may_differ() -> Result<(), Box<dyn std::error::Error>> {
        let doc = parse_html("<div data-composition-id=\"main\"></div>", None)?;
        let one = project(1, "a")?;
        assert!(is_saved(&one, &doc, &project(40, "a")?));
        assert!(!is_saved(&one, &doc, &project(40, "b")?));

        let mut labelled = one.clone();
        labelled.active_comp_mut().and_then(|c| c.layers.first_mut()).ok_or("no layer")?.label = 7;
        assert!(!is_saved(&labelled, &doc, &one));

        let mut parented = one.clone();
        let layer = parented.active_comp_mut().and_then(|c| c.layers.first_mut()).ok_or("no layer")?;
        layer.parent_id = Some(layer.uid);
        assert!(!is_saved(&parented, &doc, &one));
        Ok(())
    }
}
