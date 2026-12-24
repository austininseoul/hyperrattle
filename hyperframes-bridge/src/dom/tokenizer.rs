//! HTML tokenizer + tree builder.

use super::{Attr, Dom, ElementData, Node, NodeId, NodeKind, Span};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];

pub(super) fn is_void(tag: &str) -> bool {
    VOID.contains(&tag)
}

/// Elements whose content is raw text (no nested markup).
pub(super) fn is_raw_text(tag: &str) -> bool {
    matches!(tag, "script" | "style")
}

fn is_escapable_raw_text(tag: &str) -> bool {
    matches!(tag, "textarea" | "title")
}

/// Tags implicitly closed when `new` opens inside `open`.
fn implies_end(open: &str, new: &str) -> bool {
    match open {
        "p" => matches!(
            new,
            "address" | "article" | "aside" | "blockquote" | "div" | "dl" | "fieldset" | "figure" | "footer" | "form"
                | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hr" | "main" | "nav" | "ol" | "p" | "pre"
                | "section" | "table" | "ul"
        ),
        "li" => new == "li",
        "dt" | "dd" => matches!(new, "dt" | "dd"),
        "option" => matches!(new, "option" | "optgroup"),
        "td" | "th" => matches!(new, "td" | "th" | "tr" | "tbody" | "tfoot"),
        "tr" => matches!(new, "tr" | "tbody" | "tfoot"),
        "thead" | "tbody" => matches!(new, "tbody" | "tfoot"),
        "head" => new == "body",
        _ => false,
    }
}

/// Decodes named (common subset) and numeric character references.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        if let Some(c) = end.and_then(|end| decode_one(&rest[1..end])) {
            out.push(c);
            rest = &rest[end.unwrap_or(0) + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn decode_one(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "bull" => '•',
        "middot" => '·',
        "times" => '×',
        "divide" => '÷',
        "deg" => '°',
        "plusmn" => '±',
        "larr" => '←',
        "uarr" => '↑',
        "rarr" => '→',
        "darr" => '↓',
        "check" => '✓',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        "lsaquo" => '\u{2039}',
        "rsaquo" => '\u{203a}',
        "laquo" => '«',
        "raquo" => '»',
        "sbquo" => '\u{201a}',
        "bdquo" => '\u{201e}',
        "minus" => '\u{2212}',
        "prime" => '\u{2032}',
        "Prime" => '\u{2033}',
        "harr" => '\u{2194}',
        "dagger" => '\u{2020}',
        "Dagger" => '\u{2021}',
        "permil" => '\u{2030}',
        "infin" => '∞',
        "asymp" => '≈',
        "ne" => '≠',
        "le" => '≤',
        "ge" => '≥',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "thinsp" => '\u{2009}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        "shy" => '\u{ad}',
        _ => return None,
    })
}

struct StartTag {
    raw_tag: String,
    attrs: Vec<Attr>,
    self_closing: bool,
    end: usize,
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

/// Parses a start tag at `at` (which points to `<`). `None` when it is unterminated.
fn read_start_tag(html: &str, at: usize) -> Option<StartTag> {
    let b = html.as_bytes();
    let mut i = at + 1;
    while b.get(i).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'>' && *c != b'/') {
        i += 1;
    }
    let raw_tag = html[at + 1..i].to_string();
    let mut attrs = Vec::new();
    loop {
        i = skip_ws(b, i);
        match *b.get(i)? {
            b'>' => return Some(StartTag { raw_tag, attrs, self_closing: false, end: i + 1 }),
            b'/' => {
                if b.get(i + 1) == Some(&b'>') {
                    return Some(StartTag { raw_tag, attrs, self_closing: true, end: i + 2 });
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let name_start = i;
        i += 1;
        while b.get(i).is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b'=' | b'>' | b'/')) {
            i += 1;
        }
        let name_end = i;
        let mut attr = Attr {
            name: html[name_start..name_end].to_string(),
            value: String::new(),
            span: Some((name_start, name_end)),
            value_span: None,
            quote: None,
        };
        let eq = skip_ws(b, i);
        if b.get(eq) == Some(&b'=') {
            let v = skip_ws(b, eq + 1);
            let (value_span, end) = match b.get(v)? {
                q @ (b'"' | b'\'') => {
                    let close = v + 1 + b.get(v + 1..)?.iter().position(|c| c == q)?;
                    attr.quote = Some(char::from(*q));
                    ((v + 1, close), close + 1)
                }
                _ => {
                    let mut e = v;
                    while b.get(e).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'>') {
                        e += 1;
                    }
                    ((v, e), e)
                }
            };
            attr.value = decode_entities(&html[value_span.0..value_span.1]);
            attr.value_span = Some(value_span);
            attr.span = Some((name_start, end));
            i = end;
        }
        attrs.push(attr);
    }
}

/// Finds `</tag` (ASCII case-insensitive, followed by a delimiter) at or after `from`.
fn find_close(html: &str, from: usize, tag: &str) -> Option<usize> {
    let b = html.as_bytes();
    let t = tag.as_bytes();
    let mut i = from;
    while let Some(off) = b.get(i..)?.windows(2).position(|w| w == b"</") {
        let at = i + off;
        let name = b.get(at + 2..at + 2 + t.len());
        let delim = b.get(at + 2 + t.len());
        if name.is_some_and(|n| n.eq_ignore_ascii_case(t))
            && delim.is_none_or(|d| d.is_ascii_whitespace() || matches!(d, b'>' | b'/'))
        {
            return Some(at);
        }
        i = at + 2;
    }
    None
}

struct Builder<'a> {
    html: &'a str,
    dom: Dom,
    /// Open elements, outermost first; index 0 is the document.
    stack: Vec<NodeId>,
    foreign_depth: usize,
}

impl Builder<'_> {
    fn top(&self) -> NodeId {
        self.stack.last().copied().unwrap_or(0)
    }

    fn push(&mut self, kind: NodeKind, span: Span) -> NodeId {
        let parent = self.top();
        let id = self.dom.nodes.len();
        self.dom.nodes.push(Node { parent: Some(parent), children: Vec::new(), kind, span: Some(span) });
        self.dom.nodes[parent].children.push(id);
        id
    }

    fn text(&mut self, start: usize, end: usize) {
        if start < end {
            let decoded = decode_entities(&self.html[start..end]);
            self.push(NodeKind::Text(decoded), (start, end));
        }
    }

    /// Pops the innermost open element, closing it at `end` with an optional end tag span.
    fn pop(&mut self, end: usize, end_tag: Option<Span>) {
        if self.stack.len() <= 1 {
            return;
        }
        if let Some(id) = self.stack.pop() {
            let node = &mut self.dom.nodes[id];
            if let Some(s) = node.span.as_mut() {
                s.1 = end;
            }
            if let NodeKind::Element(e) = &mut node.kind {
                e.end_tag = end_tag;
                if matches!(e.tag.as_str(), "svg" | "math") {
                    self.foreign_depth = self.foreign_depth.saturating_sub(1);
                }
            }
        }
    }

    fn open(&mut self, at: usize, st: StartTag) -> usize {
        let tag = st.raw_tag.to_ascii_lowercase();
        while self.foreign_depth == 0 && implies_end(self.dom.tag(self.top()), &tag) {
            self.pop(at, None);
        }
        let end = st.end;
        let foreign = self.foreign_depth > 0 || matches!(tag.as_str(), "svg" | "math") || tag.starts_with("rfx-");
        let closed = is_void(&tag) || (st.self_closing && foreign);
        let id = self.push(
            NodeKind::Element(ElementData {
                tag: tag.clone(),
                raw_tag: st.raw_tag,
                attrs: st.attrs,
                self_closing: st.self_closing,
                start_tag: Some((at, end)),
                end_tag: None,
            }),
            (at, end),
        );
        if closed {
            return end;
        }
        self.stack.push(id);
        if matches!(tag.as_str(), "svg" | "math") {
            self.foreign_depth += 1;
        }
        let raw = is_raw_text(&tag);
        if !raw && !(is_escapable_raw_text(&tag) && self.foreign_depth == 0) {
            return end;
        }
        let close = find_close(self.html, end, &tag).unwrap_or(self.html.len());
        if raw && end < close {
            self.push(NodeKind::Text(self.html[end..close].to_string()), (end, close));
        } else {
            self.text(end, close);
        }
        close
    }

    fn close(&mut self, at: usize, name: &str, end: usize) {
        let found = self.stack.iter().skip(1).rposition(|&n| self.dom.tag(n) == name);
        if let Some(pos) = found {
            while self.stack.len() > pos + 2 {
                self.pop(at, None);
            }
            self.pop(end, Some((at, end)));
        }
    }
}

impl Dom {
    /// Parses a full document or fragment. Never fails: malformed input is recovered like a browser would.
    pub fn parse(html: &str) -> Dom {
        let root = Node { parent: None, children: Vec::new(), kind: NodeKind::Document, span: Some((0, html.len())) };
        let mut b = Builder { html, dom: Dom { nodes: vec![root] }, stack: vec![0], foreign_depth: 0 };
        let bytes = html.as_bytes();
        let mut text_start = 0;
        let mut i = 0;
        while let Some(off) = bytes.get(i..).and_then(|r| r.iter().position(|c| *c == b'<')) {
            let at = i + off;
            let rest = &html[at..];
            let next = bytes.get(at + 1).copied().unwrap_or(0);
            if rest.starts_with("<!--") {
                b.text(text_start, at);
                let (inner_end, end) = html[at + 4..]
                    .find("-->")
                    .map_or((html.len(), html.len()), |e| (at + 4 + e, at + 7 + e));
                b.push(NodeKind::Comment(html[at + 4..inner_end].to_string()), (at, end));
                i = end;
            } else if rest.starts_with("<![CDATA[") && b.foreign_depth > 0 {
                b.text(text_start, at);
                let (inner_end, end) =
                    rest.find("]]>").map_or((html.len(), html.len()), |e| (at + e, at + e + 3));
                b.push(NodeKind::Text(html[at + 9..inner_end].to_string()), (at, end));
                i = end;
            } else if next == b'!' || next == b'?' {
                b.text(text_start, at);
                let end = rest.find('>').map_or(html.len(), |e| at + e + 1);
                let inner = html[at + 2..end].trim_end_matches('>').to_string();
                let is_doctype = inner.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("doctype"));
                b.push(if is_doctype { NodeKind::Doctype(inner) } else { NodeKind::Comment(inner) }, (at, end));
                i = end;
            } else if next == b'/' && bytes.get(at + 2).is_some_and(u8::is_ascii_alphabetic) {
                b.text(text_start, at);
                let end = rest.find('>').map_or(html.len(), |e| at + e + 1);
                let name = html[at + 2..end]
                    .split(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                b.close(at, &name, end);
                i = end;
            } else if next.is_ascii_alphabetic() {
                let Some(st) = read_start_tag(html, at) else {
                    break;
                };
                b.text(text_start, at);
                i = b.open(at, st);
            } else {
                i = at + 1;
                continue;
            }
            text_start = i;
        }
        b.text(text_start.min(html.len()), html.len());
        while b.stack.len() > 1 {
            b.pop(html.len(), None);
        }
        b.dom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_exact() {
        let h = "<!doctype html><div id=\"a\" data-x='1 &amp; 2' hidden q=z>hé &lt;b&gt;<br>x</div><!--c-->";
        let d = Dom::parse(h);
        let div = d.element_by_id("a").unwrap();
        let NodeKind::Element(e) = &d.nodes[div].kind else { panic!() };
        let cut = |s: Option<Span>| s.map(|s| &h[s.0..s.1]).unwrap();
        assert_eq!(cut(e.start_tag), "<div id=\"a\" data-x='1 &amp; 2' hidden q=z>");
        assert_eq!(cut(e.end_tag), "</div>");
        assert_eq!(cut(e.attrs[1].span), "data-x='1 &amp; 2'");
        assert_eq!(cut(e.attrs[1].value_span), "1 &amp; 2");
        assert_eq!(e.attrs[1].value, "1 & 2");
        assert_eq!(e.attrs[2].value_span, None);
        assert_eq!(cut(e.attrs[3].value_span), "z");
        assert_eq!(d.text_content(div), "hé <b>x");
    }

    #[test]
    fn raw_text_and_implied_ends() {
        let d = Dom::parse("<ul><li>a<li>b</ul><script>if(a<b){'</div>'}</script><p>x<div/>y</div>");
        assert_eq!(d.query_selector_all(0, "li").len(), 2);
        let s = d.query_selector(0, "script").unwrap();
        assert_eq!(d.text_content(s), "if(a<b){'</div>'}");
        let p = d.query_selector(0, "p").unwrap();
        assert_eq!(d.text_content(p), "x");
        assert_eq!(d.text_content(d.query_selector(0, "div").unwrap()), "y");
    }

    #[test]
    fn svg_self_closing_and_deep_nesting() {
        let d = Dom::parse("<svg><rect/><g><circle r=1 /></g></svg><rfx-camera zoom=1 /><b>t</b>");
        assert_eq!(d.child_elements(0).len(), 3);
        let deep = "<div>".repeat(100_000);
        let d = Dom::parse(&deep);
        assert_eq!(d.descendants(0).len(), 100_000);
        assert!(d.outer_html(1).len() > 500_000);
    }

    #[test]
    fn decodes_html5_typography_entities() {
        assert_eq!(decode_entities("&lsaquo; Notes"), "\u{2039} Notes");
        let dom = Dom::parse("<span>&lsaquo; Notes</span>");
        let span = dom.query_selector(0, "span").unwrap();
        assert_eq!(dom.text_content(span), "\u{2039} Notes");

        let cases = [
            ("&lsaquo;", "\u{2039}"),
            ("&rsaquo;", "\u{203A}"),
            ("&laquo;", "\u{00AB}"),
            ("&raquo;", "\u{00BB}"),
            ("&mdash;", "\u{2014}"),
            ("&ndash;", "\u{2013}"),
            ("&hellip;", "\u{2026}"),
            ("&nbsp;", "\u{00A0}"),
            ("&middot;", "\u{00B7}"),
            ("&bull;", "\u{2022}"),
            ("&lsquo;", "\u{2018}"),
            ("&rsquo;", "\u{2019}"),
            ("&ldquo;", "\u{201C}"),
            ("&rdquo;", "\u{201D}"),
            ("&times;", "\u{00D7}"),
            ("&copy;", "\u{00A9}"),
            ("&reg;", "\u{00AE}"),
            ("&trade;", "\u{2122}"),
            ("&rarr;", "\u{2192}"),
            ("&larr;", "\u{2190}"),
            ("&uarr;", "\u{2191}"),
            ("&darr;", "\u{2193}"),
            ("&deg;", "\u{00B0}"),
            ("&plusmn;", "\u{00B1}"),
            ("&euro;", "\u{20AC}"),
            ("&pound;", "\u{00A3}"),
            ("&yen;", "\u{00A5}"),
            ("&cent;", "\u{00A2}"),
            ("&check;", "\u{2713}"),
        ];
        for (entity, expected) in cases {
            assert_eq!(decode_entities(entity), expected, "entity {entity}");
        }
    }
}
