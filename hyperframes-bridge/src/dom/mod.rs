//! Span-preserving HTML DOM.
//!
//! Every node parsed from source carries exact byte spans into the original HTML so that the
//! patcher can perform surgical edits. Nodes synthesised later (by scripts or sub-composition
//! expansion) have `span == None`.

pub mod selector;
pub mod serialize;
pub mod tokenizer;

pub type NodeId = usize;
/// Half-open byte range into the source HTML.
pub type Span = (usize, usize);

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    /// Attribute name exactly as authored (lookups are ASCII case-insensitive).
    pub name: String,
    /// Entity-decoded value (empty for valueless attributes).
    pub value: String,
    /// Whole attribute: from first name byte to just past the closing quote / value.
    pub span: Option<Span>,
    /// Raw value bytes, excluding quotes. `None` for valueless attributes.
    pub value_span: Option<Span>,
    /// `'"'`, `'\''`, or `None` when unquoted / valueless.
    pub quote: Option<char>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElementData {
    /// Lowercased tag name.
    pub tag: String,
    /// Tag name as authored (`linearGradient`).
    pub raw_tag: String,
    pub attrs: Vec<Attr>,
    pub self_closing: bool,
    /// `<tag ...>` span including both angle brackets.
    pub start_tag: Option<Span>,
    /// `</tag>` span; `None` when omitted, void, or self-closing.
    pub end_tag: Option<Span>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    Document,
    Element(ElementData),
    /// Entity-decoded text (raw, undecoded for `<script>` / `<style>` content).
    Text(String),
    Comment(String),
    Doctype(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub kind: NodeKind,
    /// Full outer span (start tag through end tag). `None` for synthesised nodes.
    pub span: Option<Span>,
}

/// Arena DOM. `nodes[0]` is always the `Document` node. Detached nodes stay in the arena with
/// `parent == None`.
#[derive(Clone, Debug, PartialEq)]
pub struct Dom {
    pub nodes: Vec<Node>,
}
