//! Arena accessors, mutation, stable element keys, and HTML serialisation.

use super::tokenizer::{is_raw_text, is_void};
use super::{Attr, Dom, ElementData, Node, NodeId, NodeKind};

/// Escapes text content (`&`, `<`, `>`).
pub fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Escapes an attribute value for the given quote character.
pub fn escape_attr(s: &str, quote: char) -> String {
    let s = s.replace('&', "&amp;");
    if quote == '\'' { s.replace('\'', "&#39;") } else { s.replace('"', "&quot;") }
}

enum Step {
    Open(NodeId),
    Close(NodeId),
}

impl Dom {
    pub fn element(&self, n: NodeId) -> Option<&ElementData> {
        match self.nodes.get(n).map(|n| &n.kind) {
            Some(NodeKind::Element(e)) => Some(e),
            _ => None,
        }
    }

    fn element_mut(&mut self, n: NodeId) -> Option<&mut ElementData> {
        match self.nodes.get_mut(n).map(|n| &mut n.kind) {
            Some(NodeKind::Element(e)) => Some(e),
            _ => None,
        }
    }

    /// Lowercased tag, or `""` for non-elements.
    pub fn tag(&self, n: NodeId) -> &str {
        self.element(n).map_or("", |e| e.tag.as_str())
    }

    pub fn is_element(&self, n: NodeId) -> bool {
        self.element(n).is_some()
    }

    /// First attribute node with this name.
    pub fn attr_node(&self, n: NodeId, name: &str) -> Option<&Attr> {
        self.element(n)?.attrs.iter().find(|a| a.name.eq_ignore_ascii_case(name))
    }

    pub fn attr(&self, n: NodeId, name: &str) -> Option<&str> {
        self.attr_node(n, name).map(|a| a.value.as_str())
    }

    pub fn has_attr(&self, n: NodeId, name: &str) -> bool {
        self.attr(n, name).is_some()
    }

    pub fn set_attr(&mut self, n: NodeId, name: &str, value: &str) {
        if let Some(e) = self.element_mut(n) {
            if let Some(a) = e.attrs.iter_mut().find(|a| a.name.eq_ignore_ascii_case(name)) {
                a.value = value.to_string();
            } else {
                e.attrs.push(Attr {
                    name: name.to_string(),
                    value: value.to_string(),
                    span: None,
                    value_span: None,
                    quote: Some('"'),
                });
            }
        }
    }

    pub fn remove_attr(&mut self, n: NodeId, name: &str) {
        if let Some(e) = self.element_mut(n) {
            e.attrs.retain(|a| !a.name.eq_ignore_ascii_case(name));
        }
    }

    pub fn classes(&self, n: NodeId) -> Vec<&str> {
        self.attr(n, "class").map(|c| c.split_ascii_whitespace().collect()).unwrap_or_default()
    }

    pub fn parent(&self, n: NodeId) -> Option<NodeId> {
        self.nodes.get(n)?.parent
    }

    pub fn children(&self, n: NodeId) -> &[NodeId] {
        self.nodes.get(n).map_or(&[], |n| n.children.as_slice())
    }

    /// Element children only.
    pub fn child_elements(&self, n: NodeId) -> Vec<NodeId> {
        self.children(n).iter().copied().filter(|&c| self.is_element(c)).collect()
    }

    /// All descendant node ids in document order, excluding `n`.
    pub fn descendants(&self, n: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(n).iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            out.push(id);
            stack.extend(self.children(id).iter().rev());
        }
        out
    }

    pub fn element_by_id(&self, id: &str) -> Option<NodeId> {
        let mut hits = (0..self.nodes.len()).filter(|&n| self.attr(n, "id") == Some(id) && self.is_attached(n));
        let first = hits.next()?;
        if hits.next().is_none() {
            return Some(first);
        }
        self.descendants(0).into_iter().find(|&n| self.attr(n, "id") == Some(id))
    }

    pub fn is_attached(&self, n: NodeId) -> bool {
        let mut cur = n;
        while let Some(p) = self.parent(cur) {
            cur = p;
        }
        cur == 0
    }

    pub fn body(&self) -> Option<NodeId> {
        self.descendants(0).into_iter().find(|&n| self.tag(n) == "body")
    }

    pub fn text_content(&self, n: NodeId) -> String {
        if let Some(NodeKind::Text(t)) = self.nodes.get(n).map(|n| &n.kind) {
            return t.clone();
        }
        let mut out = String::new();
        for d in self.descendants(n) {
            if let NodeKind::Text(t) = &self.nodes[d].kind {
                out.push_str(t);
            }
        }
        out
    }

    /// Replaces all children with one text node.
    pub fn set_text_content(&mut self, n: NodeId, text: &str) {
        if let Some(Node { kind: NodeKind::Text(t), .. }) = self.nodes.get_mut(n) {
            *t = text.to_string();
            return;
        }
        for c in self.children(n).to_vec() {
            self.detach(c);
        }
        if !text.is_empty() {
            let t = self.create_text(text);
            self.append_child(n, t);
        }
    }

    fn create(&mut self, kind: NodeKind) -> NodeId {
        self.nodes.push(Node { parent: None, children: Vec::new(), kind, span: None });
        self.nodes.len() - 1
    }

    pub fn create_element(&mut self, tag: &str) -> NodeId {
        self.create(NodeKind::Element(ElementData {
            tag: tag.to_ascii_lowercase(),
            raw_tag: tag.to_string(),
            attrs: Vec::new(),
            self_closing: false,
            start_tag: None,
            end_tag: None,
        }))
    }

    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.create(NodeKind::Text(text.to_string()))
    }

    /// Appends (moving if already attached).
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.insert_before(parent, child, None);
    }

    /// `before == None` appends. Inserting a node into its own subtree is ignored.
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>) {
        if parent >= self.nodes.len() || child >= self.nodes.len() || before == Some(child) {
            return;
        }
        let mut cur = Some(parent);
        while let Some(p) = cur {
            if p == child {
                return;
            }
            cur = self.parent(p);
        }
        self.detach(child);
        let at = before.and_then(|b| self.children(parent).iter().position(|&c| c == b));
        let kids = &mut self.nodes[parent].children;
        kids.insert(at.unwrap_or(kids.len()), child);
        self.nodes[child].parent = Some(parent);
    }

    pub fn detach(&mut self, n: NodeId) {
        if let Some(p) = self.parent(n) {
            self.nodes[p].children.retain(|&c| c != n);
            self.nodes[n].parent = None;
        }
    }

    /// Copies `src`'s subtree `n` into `self` as detached, synthesised nodes.
    fn import_subtree(&mut self, src: &Dom, n: NodeId) -> NodeId {
        let copy = |dom: &mut Dom, n: NodeId| {
            let mut kind = src.nodes.get(n).map_or(NodeKind::Text(String::new()), |n| n.kind.clone());
            if let NodeKind::Element(e) = &mut kind {
                e.start_tag = None;
                e.end_tag = None;
                for a in &mut e.attrs {
                    a.span = None;
                    a.value_span = None;
                }
            }
            dom.create(kind)
        };
        let root = copy(self, n);
        let mut stack = vec![(n, root)];
        while let Some((from, to)) = stack.pop() {
            for &c in src.children(from) {
                let id = copy(self, c);
                self.nodes[id].parent = Some(to);
                self.nodes[to].children.push(id);
                stack.push((c, id));
            }
        }
        root
    }

    /// Deep clone; clones are synthesised (`span == None`) and detached.
    pub fn clone_subtree(&mut self, n: NodeId) -> NodeId {
        let src = self.clone();
        self.import_subtree(&src, n)
    }

    /// Parses `html` and appends its nodes (synthesised, `span == None`) under `parent`; returns the new top-level ids.
    pub fn append_fragment(&mut self, parent: NodeId, html: &str) -> Vec<NodeId> {
        let in_svg = self.closest(parent, "svg").is_some();
        let src = Dom::parse(&if in_svg { format!("<svg>{html}</svg>") } else { html.to_string() });
        let from = if in_svg { src.child_elements(0).first().copied().unwrap_or(0) } else { 0 };
        let mut out = Vec::new();
        for &c in src.children(from) {
            let id = self.import_subtree(&src, c);
            self.append_child(parent, id);
            out.push(id);
        }
        out
    }

    fn write_nodes(&self, roots: &[NodeId]) -> String {
        let mut out = String::new();
        let mut stack: Vec<Step> = roots.iter().rev().map(|&n| Step::Open(n)).collect();
        while let Some(step) = stack.pop() {
            match step {
                Step::Close(n) => {
                    if let Some(e) = self.element(n) {
                        out.push_str("</");
                        out.push_str(&e.raw_tag);
                        out.push('>');
                    }
                }
                Step::Open(n) => match &self.nodes[n].kind {
                    NodeKind::Document => stack.extend(self.children(n).iter().rev().map(|&c| Step::Open(c))),
                    NodeKind::Text(t) => {
                        if self.parent(n).is_some_and(|p| is_raw_text(self.tag(p))) {
                            out.push_str(t);
                        } else {
                            out.push_str(&escape_text(t));
                        }
                    }
                    NodeKind::Comment(c) => {
                        out.push_str("<!--");
                        out.push_str(c);
                        out.push_str("-->");
                    }
                    NodeKind::Doctype(d) => {
                        out.push_str("<!");
                        out.push_str(d);
                        out.push('>');
                    }
                    NodeKind::Element(e) => {
                        out.push('<');
                        out.push_str(&e.raw_tag);
                        for a in &e.attrs {
                            out.push(' ');
                            out.push_str(&a.name);
                            if a.quote.is_some() || !a.value.is_empty() {
                                out.push_str("=\"");
                                out.push_str(&escape_attr(&a.value, '"'));
                                out.push('"');
                            }
                        }
                        out.push('>');
                        if !is_void(&e.tag) {
                            stack.push(Step::Close(n));
                            stack.extend(self.children(n).iter().rev().map(|&c| Step::Open(c)));
                        }
                    }
                },
            }
        }
        out
    }

    pub fn inner_html(&self, n: NodeId) -> String {
        self.write_nodes(self.children(n))
    }

    pub fn outer_html(&self, n: NodeId) -> String {
        if n < self.nodes.len() { self.write_nodes(&[n]) } else { String::new() }
    }

    /// Stable address: the `id` attribute when present and first in document order for that id,
    /// else `data-hf-id`, else `"{tag}-{ordinal}"` where ordinal is the element's 1-based
    /// document-order position among same-tag source elements, else `"gen-{node}"` for
    /// synthesised nodes.
    pub fn element_key(&self, n: NodeId) -> String {
        let Some(e) = self.element(n) else { return String::new() };
        // Source nodes are stored in document order, so arena order is document order for them.
        let first_with = |name: &str, v: &str| (0..n).all(|m| self.attr(m, name) != Some(v));
        for name in ["id", "data-hf-id"] {
            if let Some(v) = self.attr(n, name).filter(|v| !v.is_empty())
                && first_with(name, v)
            {
                return v.to_string();
            }
        }
        if e.start_tag.is_none() {
            return format!("gen-{n}");
        }
        let same = |m: &NodeId| self.element(*m).is_some_and(|o| o.tag == e.tag && o.start_tag.is_some());
        format!("{}-{}", e.tag, (0..=n).filter(same).count())
    }

    /// Inverse of [`Dom::element_key`]; also accepts a bare `data-hf-id` or an `#id` prefix.
    pub fn find_by_key(&self, key: &str) -> Option<NodeId> {
        let key = key.strip_prefix('#').unwrap_or(key);
        if key.is_empty() {
            return None;
        }
        for name in ["id", "data-hf-id"] {
            if let Some(n) = (0..self.nodes.len()).find(|&n| self.attr(n, name) == Some(key)) {
                return Some(n);
            }
        }
        let (tag, num) = key.rsplit_once('-')?;
        let num: usize = num.parse().ok()?;
        if tag == "gen" {
            return Some(num).filter(|&n| self.is_element(n));
        }
        (0..self.nodes.len())
            .filter(|&m| self.element(m).is_some_and(|o| o.tag == tag && o.start_tag.is_some()))
            .nth(num.checked_sub(1)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        let d = Dom::parse("<div id=a><p></p><p data-hf-id=\"hf-1\"></p><p id=a></p></div><div></div>");
        for n in d.descendants(0) {
            assert_eq!(d.find_by_key(&d.element_key(n)), Some(n), "{}", d.element_key(n));
        }
    }

    #[test]
    fn mutation_and_serialisation() {
        let mut d = Dom::parse("<svg viewBox=\"0 0 1 1\"></svg>");
        let svg = d.query_selector(0, "svg").unwrap();
        let ids = d.append_fragment(svg, "<linearGradient id=\"g\"/><rect/>");
        assert_eq!(ids.len(), 2);
        d.set_attr(ids[1], "fill", "\"a&b\"");
        assert_eq!(
            d.outer_html(svg),
            "<svg viewBox=\"0 0 1 1\"><linearGradient id=\"g\"></linearGradient><rect fill=\"&quot;a&amp;b&quot;\"></rect></svg>"
        );
        let c = d.clone_subtree(svg);
        assert_eq!(d.outer_html(c), d.outer_html(svg));
        d.append_child(ids[1], svg);
        assert_eq!(d.parent(svg), Some(0));
    }
}
