//! Tolerant HTML tree with exact UTF-8 byte spans, shared by the parser and the patcher.
//!
//! Nodes are stored in document order, so a subtree is the index range `n + 1..nodes[n].end`
//! and no walk ever recurses (input nesting depth is unbounded). Every span boundary sits next
//! to an ASCII delimiter and is therefore always a `char` boundary.

pub type Span = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Element,
    Text,
    /// Comments, doctype and processing instructions.
    Other,
}

#[derive(Clone, Debug)]
pub struct Attr {
    /// Lower-cased.
    pub name: String,
    /// Entity-decoded.
    pub value: String,
    /// Name through closing quote.
    pub span: Span,
    /// Raw value without quotes; `None` for a bare attribute.
    pub value_span: Option<Span>,
    pub quote: Option<char>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub tag: String,
    pub attrs: Vec<Attr>,
    pub span: Span,
    /// The open tag, `<` through `>`.
    pub open: Span,
    pub inner: Span,
    pub parent: usize,
    /// Index one past the last descendant.
    pub end: usize,
    /// End of the tag name inside the open tag.
    pub name_end: usize,
    pub self_closing: bool,
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&Attr> {
        self.attrs.iter().find(|a| a.name == name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.attr(name).map(|a| a.value.as_str())
    }

    pub fn is_void(&self) -> bool {
        is_void(&self.tag)
    }
}

pub struct Dom<'a> {
    pub html: &'a str,
    pub nodes: Vec<Node>,
}

fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source" | "track" | "wbr"
    )
}

fn is_raw(tag: &str) -> bool {
    matches!(tag, "script" | "style" | "textarea" | "title")
}

pub fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "section" | "article" | "header"
            | "footer" | "main" | "table" | "tr" | "pre" | "blockquote" | "figure" | "figcaption"
    )
}

fn find_from(hay: &str, needle: &str, from: usize) -> Option<usize> {
    hay.get(from..)?.find(needle).map(|i| i + from)
}

/// Position of `</tag` (ASCII case-insensitive) at or after `from`.
fn find_close(html: &str, tag: &str, from: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut pos = from;
    while let Some(lt) = find_from(html, "</", pos) {
        let name = bytes.get(lt + 2..lt + 2 + tag.len());
        let after = bytes.get(lt + 2 + tag.len());
        if name.is_some_and(|n| n.eq_ignore_ascii_case(tag.as_bytes()))
            && after.is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'-')
        {
            return Some(lt);
        }
        pos = lt + 2;
    }
    None
}

struct OpenTag {
    tag: String,
    attrs: Vec<Attr>,
    name_end: usize,
    end: usize,
    self_closing: bool,
}

/// `lt` points at `<` followed by a letter. `None` when the tag never terminates.
fn read_open_tag(html: &str, lt: usize) -> Option<OpenTag> {
    let b = html.as_bytes();
    let mut i = lt + 1;
    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
        i += 1;
    }
    let name_end = i;
    let tag = html[lt + 1..name_end].to_ascii_lowercase();
    let mut attrs: Vec<Attr> = Vec::new();
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        match *b.get(i)? {
            b'>' => return Some(OpenTag { tag, attrs, name_end, end: i + 1, self_closing: false }),
            b'/' if b.get(i + 1) == Some(&b'>') => {
                return Some(OpenTag { tag, attrs, name_end, end: i + 2, self_closing: true });
            }
            b'/' => {
                i += 1;
                continue;
            }
            _ => {}
        }
        let start = i;
        i += 1; // a leading `=` belongs to the name
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = html[start..i].to_ascii_lowercase();
        let mut attr = Attr { name, value: String::new(), span: (start, i), value_span: None, quote: None };
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if b.get(j) == Some(&b'=') {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let first = *b.get(j)?;
            let (from, to) = if first == b'"' || first == b'\'' {
                let quote = char::from(first);
                let close = html[j + 1..].find(quote)? + j + 1;
                attr.quote = Some(quote);
                i = close + 1;
                (j + 1, close)
            } else {
                let from = j;
                while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                    j += 1;
                }
                i = j;
                (from, j)
            };
            attr.value = decode_entities(&html[from..to]);
            attr.value_span = Some((from, to));
            attr.span.1 = i;
        }
        // HTML keeps the first of duplicated attributes.
        if !attrs.iter().any(|a| a.name == attr.name) {
            attrs.push(attr);
        }
    }
}

impl<'a> Dom<'a> {
    pub fn parse(html: &'a str) -> Self {
        let len = html.len();
        let b = html.as_bytes();
        let blank = |kind, span: Span, parent| Node {
            kind,
            tag: String::new(),
            attrs: Vec::new(),
            span,
            open: (span.0, span.0),
            inner: span,
            parent,
            end: 0,
            name_end: span.0,
            self_closing: false,
        };
        let mut nodes = vec![blank(NodeKind::Document, (0, len), 0)];
        let mut stack: Vec<usize> = vec![0];
        let mut pos = 0;
        let mut text_start = 0;

        fn close(nodes: &mut [Node], count: usize, n: usize, inner_end: usize, span_end: usize) {
            nodes[n].inner.1 = inner_end;
            nodes[n].span.1 = span_end;
            nodes[n].end = count;
        }
        fn leaf(nodes: &mut Vec<Node>, mut node: Node) {
            node.end = nodes.len() + 1;
            nodes.push(node);
        }

        while let Some(lt) = find_from(html, "<", pos) {
            let top = stack.last().copied().unwrap_or(0);
            let next = b.get(lt + 1).copied().unwrap_or(0);
            let closing = next == b'/' && b.get(lt + 2).is_some_and(u8::is_ascii_alphabetic);
            if !(closing || next == b'!' || next == b'?' || next.is_ascii_alphabetic()) {
                pos = lt + 1;
                continue;
            }
            let open = if next.is_ascii_alphabetic() {
                match read_open_tag(html, lt) {
                    Some(open) => Some(open),
                    None => break, // unterminated tag: the rest is text
                }
            } else {
                None
            };
            if text_start < lt {
                leaf(&mut nodes, blank(NodeKind::Text, (text_start, lt), top));
            }
            let Some(open) = open else {
                let end = if closing {
                    let end = find_from(html, ">", lt).map_or(len, |i| i + 1);
                    let mut name_end = lt + 2;
                    while name_end < len && !b[name_end].is_ascii_whitespace() && !matches!(b[name_end], b'>' | b'/') {
                        name_end += 1;
                    }
                    let name = html[lt + 2..name_end].to_ascii_lowercase();
                    if let Some(at) = stack.iter().rposition(|&n| n != 0 && nodes[n].tag == name) {
                        let count = nodes.len();
                        for &n in &stack[at + 1..] {
                            close(&mut nodes, count, n, lt, lt);
                        }
                        close(&mut nodes, count, stack[at], lt, end);
                        stack.truncate(at);
                    }
                    end
                } else {
                    let end = if html[lt..].starts_with("<!--") {
                        find_from(html, "-->", lt + 4).map_or(len, |i| i + 3)
                    } else {
                        find_from(html, ">", lt).map_or(len, |i| i + 1)
                    };
                    leaf(&mut nodes, blank(NodeKind::Other, (lt, end), top));
                    end
                };
                pos = end;
                text_start = end;
                continue;
            };

            // Implied end tags for the two cases authors rely on.
            let mut parent = top;
            if (nodes[top].tag == "p" && is_block(&open.tag)) || (nodes[top].tag == "li" && open.tag == "li") {
                let count = nodes.len();
                close(&mut nodes, count, top, lt, lt);
                stack.pop();
                parent = stack.last().copied().unwrap_or(0);
            }
            let index = nodes.len();
            let mut node = blank(NodeKind::Element, (lt, open.end), parent);
            node.open = (lt, open.end);
            node.inner = (open.end, open.end);
            node.name_end = open.name_end;
            node.self_closing = open.self_closing;
            node.tag = open.tag;
            node.attrs = open.attrs;
            node.end = index + 1;
            pos = open.end;
            if !node.self_closing && !node.is_void() {
                if is_raw(&node.tag) {
                    let inner_end = find_close(html, &node.tag, open.end).unwrap_or(len);
                    node.inner.1 = inner_end;
                    pos = find_from(html, ">", inner_end).map_or(len, |i| i + 1);
                    node.span.1 = pos;
                } else {
                    stack.push(index);
                }
            }
            nodes.push(node);
            text_start = pos;
        }
        if text_start < len {
            let top = stack.last().copied().unwrap_or(0);
            leaf(&mut nodes, blank(NodeKind::Text, (text_start, len), top));
        }
        let count = nodes.len();
        for &n in &stack {
            close(&mut nodes, count, n, len, len);
        }
        Self { html, nodes }
    }

    pub fn slice(&self, span: Span) -> &'a str {
        self.html.get(span.0..span.1).unwrap_or("")
    }

    pub fn children(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[n].end;
        let mut i = n + 1;
        std::iter::from_fn(move || {
            (i < end).then(|| {
                let current = i;
                i = self.nodes[i].end.max(i + 1);
                current
            })
        })
    }

    pub fn elements(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.nodes.iter().enumerate().filter(|(_, n)| n.kind == NodeKind::Element)
    }

    /// Text with entities decoded, whitespace collapsed, `<br>` and block edges as `\n`.
    pub fn flat_text(&self, n: usize, preserve: bool) -> String {
        let mut out = String::new();
        let mut i = n + 1;
        let mut block_ends: Vec<usize> = Vec::new();
        fn newline(out: &mut String) {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        while i < self.nodes[n].end {
            while block_ends.last().is_some_and(|&e| e <= i) {
                block_ends.pop();
                newline(&mut out);
            }
            let node = &self.nodes[i];
            match node.kind {
                NodeKind::Text => {
                    let text = decode_entities(self.slice(node.span));
                    if preserve {
                        out.push_str(&text);
                    } else {
                        for c in text.chars() {
                            if !c.is_ascii_whitespace() {
                                out.push(c);
                            } else if !out.is_empty() && !out.ends_with([' ', '\n']) {
                                out.push(' ');
                            }
                        }
                    }
                }
                NodeKind::Element if node.tag == "br" => {
                    if !preserve && out.ends_with(' ') {
                        out.pop();
                    }
                    out.push('\n');
                }
                NodeKind::Element if matches!(node.tag.as_str(), "svg" | "template") => {
                    i = node.end;
                    continue;
                }
                NodeKind::Element if is_block(&node.tag) => {
                    if out.ends_with(' ') {
                        out.pop();
                    }
                    newline(&mut out);
                    block_ends.push(node.end);
                }
                _ => {}
            }
            i += 1;
        }
        if preserve { out } else { out.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned() }
    }
}

/// Decodes the entity at the start of `s` (which begins with `&`), with its byte length.
fn entity_at(s: &str) -> Option<(char, usize)> {
    let semi = s.bytes().take(12).position(|c| c == b';')?;
    let name = s.get(1..semi)?;
    let c = if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        char::from_u32(code).filter(|&c| c != '\0').unwrap_or('\u{fffd}')
    } else {
        match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{a0}',
            "copy" => '©',
            "reg" => '®',
            "trade" => '™',
            "deg" => '°',
            "middot" => '·',
            "bull" => '•',
            "times" => '×',
            "hellip" => '…',
            "ndash" => '–',
            "mdash" => '—',
            "lsquo" => '‘',
            "rsquo" => '’',
            "ldquo" => '“',
            "rdquo" => '”',
            "lsaquo" => '\u{2039}',
            "rsaquo" => '\u{203a}',
            "laquo" => '«',
            "raquo" => '»',
            "larr" => '←',
            "rarr" => '→',
            "uarr" => '↑',
            "darr" => '↓',
            "plusmn" => '±',
            "euro" => '€',
            "pound" => '£',
            "yen" => '¥',
            "cent" => '¢',
            "check" => '✓',
            _ => return None,
        }
    };
    Some((c, semi + 1))
}

pub fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let (c, used) = entity_at(rest).unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[used..];
    }
    out.push_str(rest);
    out
}

/// One CSS declaration; spans index the string given to [`parse_decls`].
#[derive(Clone, Debug)]
pub struct Decl {
    /// Lower-cased, except custom properties.
    pub name: String,
    /// Decoded, without `!important`.
    pub value: String,
    pub important: bool,
    pub span: Span,
    pub value_span: Span,
}

fn trim_span(s: &str, (from, to): Span) -> Span {
    let part = &s[from..to];
    let start = from + (part.len() - part.trim_start().len());
    (start, start + part.trim().len())
}

/// Splits a declaration list. With `entities` the input is a raw attribute value, where the `;`
/// of `&quot;` is not a separator.
pub fn parse_decls(raw: &str, entities: bool) -> Vec<Decl> {
    let b = raw.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut start, mut depth) = (0, 0, 0usize);
    let mut colon: Option<usize> = None;
    let mut quote: Option<char> = None;
    loop {
        let at_end = i >= b.len();
        if at_end || (b[i] == b';' && depth == 0 && quote.is_none()) {
            if let Some(colon) = colon.take() {
                let name = trim_span(raw, (start, colon));
                let value_span = trim_span(raw, (colon + 1, i.min(b.len())));
                let text = &raw[name.0..name.1];
                if !text.is_empty() {
                    let raw_value = &raw[value_span.0..value_span.1];
                    let mut value = if entities { decode_entities(raw_value) } else { raw_value.to_owned() };
                    let important = value.to_ascii_lowercase().ends_with("!important");
                    if important {
                        value.truncate(value.len() - "!important".len());
                        value.truncate(value.trim_end().len());
                    }
                    out.push(Decl {
                        name: if text.starts_with("--") { text.to_owned() } else { text.to_ascii_lowercase() },
                        value,
                        important,
                        span: (name.0, value_span.1),
                        value_span,
                    });
                }
            }
            if at_end {
                return out;
            }
            i += 1;
            start = i;
            continue;
        }
        let (c, used) = match b[i] {
            b'&' if entities => entity_at(&raw[i..]).unwrap_or(('&', 1)),
            c => (if c.is_ascii() { char::from(c) } else { 'x' }, 1),
        };
        match (quote, c) {
            (Some(_), '\\') => i += 1,
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, '/') if b.get(i + 1) == Some(&b'*') => {
                let end = find_from(raw, "*/", i + 2).map_or(b.len(), |e| e + 2);
                if raw[start..i].trim().is_empty() {
                    start = end;
                }
                i = end;
                continue;
            }
            (None, ':') if colon.is_none() => colon = Some(i),
            _ => {}
        }
        i += used;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_exact_with_non_ascii_text() {
        let html = "<p title='é&amp;x' data-a=1 hidden>日本<br>語 😀</p>tail";
        let dom = Dom::parse(html);
        let p = &dom.nodes[1];
        assert_eq!(dom.slice(p.inner), "日本<br>語 😀");
        assert_eq!(&html[p.span.1..], "tail");
        assert_eq!(p.value("title"), Some("é&x"));
        assert_eq!(dom.slice(p.attrs[0].span), "title='é&amp;x'");
        assert_eq!(p.attrs[1].quote, None);
        assert_eq!(p.attrs[2].value_span, None);
        assert_eq!(dom.flat_text(1, false), "日本\n語 😀");
    }

    #[test]
    fn unclosed_and_stray_tags_keep_structure() {
        let dom = Dom::parse("<div><b>x</div><i>y</i></u><script>if(a<b){'</div>'}</script><img><em>z");
        let tops: Vec<_> = dom.children(0).map(|n| dom.nodes[n].tag.clone()).collect();
        assert_eq!(tops, ["div", "i", "script", "img", "em"]);
        let script = dom.elements().find(|(_, n)| n.tag == "script").map(|(_, n)| n.inner);
        assert_eq!(script.map(|s| dom.slice(s)), Some("if(a<b){'</div>'}"));
    }

    #[test]
    fn declarations_ignore_semicolons_in_entities_quotes_and_urls() {
        let raw = "font-family: &quot;A;B&quot;, x; background:url(data:a;b) ; /* c:d; */ color : red !important";
        let d = parse_decls(raw, true);
        assert_eq!(d.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["font-family", "background", "color"]);
        assert_eq!(d[0].value, "\"A;B\", x");
        assert_eq!(&raw[d[1].span.0..d[1].span.1], "background:url(data:a;b)");
        assert!(d[2].important && d[2].value == "red");
    }
}
