//! Stylesheet parser (rules, `@media`, `@supports`, `@keyframes`, `@font-face`, nesting) with spans.
use super::values::{UnitCtx, parse_len, split_top_level};
use crate::dom::Span;
use crate::dom::selector::SelectorList;

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    /// Lowercased (custom properties keep case).
    pub name: String,
    pub value: String,
    pub important: bool,
    /// Spans relative to the parsed text: whole `name: value` (without `;`), and trimmed value only.
    pub span: Span,
    pub value_span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub selectors: SelectorList,
    pub decls: Vec<Declaration>,
    /// `{ ... }` interior span relative to the parsed text.
    pub body_span: Span,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyframesRule {
    pub name: String,
    /// `(offset 0..=1, declarations)` sorted by offset; comma lists expanded.
    pub frames: Vec<(f64, Vec<Declaration>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    pub keyframes: Vec<KeyframesRule>,
    /// `(family, src url)` from `@font-face`.
    pub font_faces: Vec<(String, String)>,
}

const MAX_NESTING: u32 = 32;
/// Cap on the selector cross product produced by nesting.
const MAX_SELECTORS: usize = 256;
const MAX_SELECTOR_BYTES: usize = 64 * 1024;

/// Index past the comment opening at `i`, or `None` when there is none.
fn comment_end(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'/') || b.get(i + 1) != Some(&b'*') {
        return None;
    }
    let body = b.get(i + 2..)?;
    Some(body.windows(2).position(|w| w == b"*/").map_or(b.len(), |p| i + 4 + p))
}

/// Index past the string opening at `i`; an unescaped newline ends a bad string.
fn string_end(b: &[u8], i: usize) -> usize {
    let quote = b.get(i).copied();
    let mut j = i + 1;
    while let Some(&c) = b.get(j) {
        match c {
            b'\\' => j += 2,
            b'\n' => return j,
            _ if Some(c) == quote => return j + 1,
            _ => j += 1,
        }
    }
    b.len()
}

/// Index of the next `;`, `{` or `}` outside strings, comments and brackets, else `end`.
fn terminator(b: &[u8], mut i: usize, end: usize) -> usize {
    let mut depth = 0usize;
    while i < end {
        if let Some(next) = comment_end(b, i) {
            i = next;
            continue;
        }
        match b.get(i) {
            Some(b'"' | b'\'') => {
                i = string_end(b, i);
                continue;
            }
            Some(b'\\') => i += 1,
            Some(b'(' | b'[') => depth += 1,
            Some(b')' | b']') => depth = depth.saturating_sub(1),
            Some(b';' | b'{' | b'}') if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    end
}

/// Index of the `}` closing the block whose interior starts at `i`, else `end`.
fn block_end(b: &[u8], mut i: usize, end: usize) -> usize {
    let mut depth = 0usize;
    loop {
        let t = terminator(b, i, end);
        match b.get(t) {
            _ if t >= end => return end,
            Some(b'{') => depth += 1,
            Some(b'}') if depth == 0 => return t,
            Some(b'}') => depth -= 1,
            _ => {}
        }
        i = t + 1;
    }
}

fn skip_trivia(b: &[u8], mut i: usize, end: usize) -> usize {
    while i < end {
        if let Some(next) = comment_end(b, i) {
            i = next;
        } else if b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        } else {
            break;
        }
    }
    i.min(end)
}

/// End of the last byte in `start..end` that is neither whitespace nor part of a comment.
fn significant_end(b: &[u8], start: usize, end: usize) -> usize {
    let (mut i, mut last) = (start, start);
    while i < end {
        if let Some(next) = comment_end(b, i) {
            i = next;
            continue;
        }
        let next = match b.get(i) {
            Some(b'"' | b'\'') => string_end(b, i),
            Some(b'\\') => i + 2,
            Some(c) if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            _ => i + 1,
        };
        i = next;
        last = next.min(end);
    }
    last
}

fn strip_comments(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut from, mut i) = (String::new(), 0, 0);
    while i < b.len() {
        if let Some(next) = comment_end(b, i) {
            out.push_str(s.get(from..i).unwrap_or(""));
            out.push(' ');
            i = next;
            from = next;
        } else {
            i = match b.get(i) {
                Some(b'"' | b'\'') => string_end(b, i),
                Some(b'\\') => i + 2,
                _ => i + 1,
            };
        }
    }
    out.push_str(s.get(from..).unwrap_or(""));
    out.trim().to_string()
}

/// Parses the statement `css[start..end]` (starting at its first significant byte) as a declaration.
fn declaration(css: &str, start: usize, end: usize) -> Option<Declaration> {
    let b = css.as_bytes();
    let end = significant_end(b, start, end);
    let text = css.get(start..end)?;
    let colon = text.find(':')?;
    let name = strip_comments(text.get(..colon)?);
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let custom = name.starts_with("--");
    let value_start = skip_trivia(b, start + colon + 1, end);
    let mut value_end = end;
    let mut important = false;
    let raw = css.get(value_start..end)?;
    if let Some(cut) = raw.len().checked_sub("important".len())
        && raw.get(cut..).is_some_and(|w| w.eq_ignore_ascii_case("important"))
    {
        let bang_end = significant_end(b, value_start, value_start + cut);
        if css.get(value_start..bang_end)?.ends_with('!') {
            important = true;
            value_end = significant_end(b, value_start, bang_end - 1);
        }
    }
    let value = strip_comments(css.get(value_start..value_end)?);
    if value.is_empty() && !custom {
        return None;
    }
    Some(Declaration {
        name: if custom { name } else { name.to_ascii_lowercase() },
        value,
        important,
        span: (start, end),
        value_span: (value_start, value_end),
    })
}

/// Expands nested selectors against their parents (`&` substitution, else descendant).
fn combine(parents: &[String], child: &str) -> Vec<String> {
    let children = split_top_level(child, ',');
    if parents.is_empty() {
        return children;
    }
    let mut out = Vec::new();
    let mut bytes = 0;
    for parent in parents {
        for child in &children {
            if out.len() >= MAX_SELECTORS || bytes >= MAX_SELECTOR_BYTES {
                return out;
            }
            let mut joined = String::new();
            let (mut quote, mut nested) = (None, false);
            for c in child.chars() {
                match quote {
                    Some(q) if c == q => quote = None,
                    None if c == '"' || c == '\'' => quote = Some(c),
                    None if c == '&' && joined.len() < MAX_SELECTOR_BYTES => {
                        joined.push_str(parent);
                        nested = true;
                        continue;
                    }
                    _ => {}
                }
                joined.push(c);
            }
            if !nested {
                joined = format!("{parent} {child}");
            }
            bytes += joined.len();
            out.push(joined);
        }
    }
    out
}

fn media_feature(feature: &str, (w, h): (f64, f64)) -> bool {
    let ctx = UnitCtx { viewport: (w, h), ..UnitCtx::default() };
    let len = |v: &str| parse_len(v, &ctx).map(|l| l.px);
    let ratio = |v: &str| match v.split_once('/') {
        Some((a, b)) => Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?),
        None => v.trim().parse::<f64>().ok(),
    };
    for (op, test) in [
        (">=", (|a, b| a >= b) as fn(f64, f64) -> bool),
        ("<=", |a, b| a <= b),
        (">", |a, b| a > b),
        ("<", |a, b| a < b),
    ] {
        if let Some((name, value)) = feature.split_once(op) {
            let actual = match name.trim() {
                "width" => w,
                "height" => h,
                _ => return false,
            };
            return len(value.trim()).is_some_and(|v| test(actual, v));
        }
    }
    let Some((name, value)) = feature.split_once(':') else {
        return matches!(feature.trim(), "width" | "height" | "color" | "hover");
    };
    let value = value.trim();
    match name.trim() {
        "min-width" => len(value).is_some_and(|v| w >= v),
        "max-width" => len(value).is_some_and(|v| w <= v),
        "width" => len(value).is_some_and(|v| w == v),
        "min-height" => len(value).is_some_and(|v| h >= v),
        "max-height" => len(value).is_some_and(|v| h <= v),
        "height" => len(value).is_some_and(|v| h == v),
        "orientation" => value == if h >= w { "portrait" } else { "landscape" },
        "aspect-ratio" => ratio(value).is_some_and(|r| (w / h - r).abs() < 1e-3),
        "min-aspect-ratio" => ratio(value).is_some_and(|r| w / h >= r),
        "max-aspect-ratio" => ratio(value).is_some_and(|r| w / h <= r),
        "prefers-reduced-motion" => value == "no-preference",
        "prefers-color-scheme" => value == "light",
        "hover" => value == "hover",
        _ => false,
    }
}

fn media_matches(query: &str, viewport: (f64, f64)) -> bool {
    let query = query.to_ascii_lowercase();
    if query.trim().is_empty() {
        return true;
    }
    split_top_level(&query, ',').iter().any(|q| {
        let spaced = q.replace('(', " (");
        let mut terms = split_top_level(&spaced, ' ');
        let negate = terms.first().is_some_and(|t| t == "not");
        if negate || terms.first().is_some_and(|t| t == "only") {
            terms.remove(0);
        }
        let any = terms.iter().any(|t| t == "or");
        let mut values = terms.iter().filter(|t| *t != "and" && *t != "or").map(|t| {
            match t.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
                Some(feature) => media_feature(feature, viewport),
                None => t == "all" || t == "screen",
            }
        });
        let result = if any { values.any(|v| v) } else { values.all(|v| v) };
        result != negate
    })
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches(['"', '\''])
}

struct Parser<'a> {
    css: &'a str,
    viewport: (f64, f64),
    sheet: Stylesheet,
}

impl Parser<'_> {
    /// Parses `start..end`, returning the declarations found directly in it.
    fn block(&mut self, start: usize, end: usize, parents: &[String], depth: u32) -> Vec<Declaration> {
        let b = self.css.as_bytes();
        let mut decls = Vec::new();
        let mut i = start;
        loop {
            i = skip_trivia(b, i, end);
            if i >= end {
                return decls;
            }
            let t = terminator(b, i, end);
            if t < end && b.get(t) == Some(&b'{') {
                let close = block_end(b, t + 1, end);
                if depth < MAX_NESTING {
                    let prelude = strip_comments(self.css.get(i..t).unwrap_or(""));
                    decls.extend(self.nested(&prelude, (t + 1, close), parents, depth + 1));
                }
                i = close + 1;
            } else {
                if b.get(i) != Some(&b'@') {
                    decls.extend(declaration(self.css, i, t));
                }
                i = t + 1;
            }
        }
    }

    /// Handles `prelude { .. }`; returns declarations that belong to the enclosing rule.
    fn nested(&mut self, prelude: &str, body: (usize, usize), parents: &[String], depth: u32) -> Vec<Declaration> {
        let (start, end) = body;
        let Some(at) = prelude.strip_prefix('@') else {
            self.style_rule(&combine(parents, prelude), body, depth);
            return Vec::new();
        };
        let name_len = at.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(at.len());
        let (name, args) = at.split_at_checked(name_len).unwrap_or((at, ""));
        let name = name.to_ascii_lowercase();
        let args = args.trim();
        let applies = match name.as_str() {
            "media" => media_matches(args, self.viewport),
            "supports" => !args.to_ascii_lowercase().starts_with("not"),
            "layer" | "container" => true,
            "font-face" => {
                self.font_face(start, end);
                false
            }
            n if n.ends_with("keyframes") => {
                self.keyframes(unquote(args), start, end);
                false
            }
            _ => false,
        };
        if !applies {
            return Vec::new();
        }
        if parents.is_empty() {
            self.block(start, end, parents, depth);
        } else {
            // Conditional group inside a style rule: its declarations target the parent selectors.
            self.style_rule(parents, body, depth);
        }
        Vec::new()
    }

    fn style_rule(&mut self, selectors: &[String], body: (usize, usize), depth: u32) {
        let index = self.sheet.rules.len();
        let decls = self.block(body.0, body.1, selectors, depth);
        if decls.is_empty() {
            return;
        }
        if let Some(selectors) = SelectorList::parse(&selectors.join(", ")) {
            // Before any nested rules, which were pushed while parsing the body.
            self.sheet.rules.insert(index, Rule { selectors, decls, body_span: body });
        }
    }

    /// Declarations of a leaf block (no nested rules).
    fn leaf(&self, start: usize, end: usize) -> Vec<Declaration> {
        let b = self.css.as_bytes();
        let mut decls = Vec::new();
        let mut i = skip_trivia(b, start, end);
        while i < end {
            let t = terminator(b, i, end);
            if t < end && b.get(t) == Some(&b'{') {
                i = block_end(b, t + 1, end) + 1;
            } else {
                decls.extend(declaration(self.css, i, t));
                i = t + 1;
            }
            i = skip_trivia(b, i, end);
        }
        decls
    }

    fn font_face(&mut self, start: usize, end: usize) {
        let decls = self.leaf(start, end);
        let value = |n: &str| decls.iter().rev().find(|d| d.name == n).map(|d| d.value.as_str());
        let (Some(family), Some(src)) = (value("font-family"), value("src")) else { return };
        let url = split_top_level(src, ',').iter().flat_map(|s| split_top_level(s, ' ')).find_map(|t| {
            let inner = t.strip_prefix("url(")?.strip_suffix(')')?;
            Some(unquote(inner).to_string())
        });
        if let Some(url) = url {
            self.sheet.font_faces.push((unquote(family).to_string(), url));
        }
    }

    fn keyframes(&mut self, name: &str, start: usize, end: usize) {
        let b = self.css.as_bytes();
        let mut frames: Vec<(f64, Vec<Declaration>)> = Vec::new();
        let mut i = skip_trivia(b, start, end);
        while i < end {
            let t = terminator(b, i, end);
            if t < end && b.get(t) == Some(&b'{') {
                let close = block_end(b, t + 1, end);
                let decls = self.leaf(t + 1, close);
                for key in strip_comments(self.css.get(i..t).unwrap_or("")).split(',') {
                    let key = key.trim().to_ascii_lowercase();
                    let offset = match key.as_str() {
                        "from" => Some(0.0),
                        "to" => Some(1.0),
                        _ => key.strip_suffix('%').and_then(|p| p.parse::<f64>().ok()).map(|p| p / 100.0),
                    };
                    if let Some(offset) = offset.filter(|o| (0.0..=1.0).contains(o)) {
                        frames.push((offset, decls.clone()));
                    }
                }
                i = close + 1;
            } else {
                i = t + 1;
            }
            i = skip_trivia(b, i, end);
        }
        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A later rule of the same name replaces the earlier one.
        self.sheet.keyframes.retain(|k| k.name != name);
        self.sheet.keyframes.push(KeyframesRule { name: name.to_string(), frames });
    }
}

/// Parses CSS text. `viewport` evaluates `@media` conditions.
pub fn parse_stylesheet(css: &str, viewport: (f64, f64)) -> Stylesheet {
    let mut parser = Parser { css, viewport, sheet: Stylesheet::default() };
    let b = css.as_bytes();
    let mut i = 0;
    // A stray `}` ends a `block` call early at top level, so feed it balanced chunks.
    while i < b.len() {
        let close = block_end(b, i, b.len());
        parser.block(i, close, &[], 0);
        i = close + 1;
    }
    parser.sheet
}

/// Parses an inline `style="..."` body.
pub fn parse_declarations(css: &str) -> Vec<Declaration> {
    Parser { css, viewport: (0.0, 0.0), sheet: Stylesheet::default() }.leaf(0, css.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(css: &str) -> Stylesheet {
        parse_stylesheet(css, (1920.0, 1080.0))
    }

    fn selectors(s: &Stylesheet) -> Vec<String> {
        s.rules.iter().map(|r| r.selectors.selectors.iter().map(|s| s.text.clone()).collect::<Vec<_>>().join(",")).collect()
    }

    #[test]
    fn declaration_spans_are_exact() {
        let css = "color : red ! important ; /* c */ width:10px/* d */;";
        let d = parse_declarations(css);
        assert_eq!(d.len(), 2);
        assert_eq!(&css[d[0].span.0..d[0].span.1], "color : red ! important");
        assert_eq!(&css[d[0].value_span.0..d[0].value_span.1], "red");
        assert!(d[0].important);
        assert_eq!(&css[d[1].span.0..d[1].span.1], "width:10px");
        assert_eq!(d[1].value, "10px");
    }

    #[test]
    fn delimiters_inside_strings_and_urls() {
        let d = parse_declarations("content: \"a;}b\"; background: url(data:image/png;base64,AA==); --Foo: 1");
        let got: Vec<_> = d.iter().map(|d| (d.name.as_str(), d.value.as_str())).collect();
        assert_eq!(
            got,
            [("content", "\"a;}b\""), ("background", "url(data:image/png;base64,AA==)"), ("--Foo", "1")]
        );
    }

    #[test]
    fn media_queries() {
        let s = sheet(
            "@media (min-width: 1000px) and (orientation: landscape) { a { x: 1 } }
             @media print { b { x: 1 } }
             @media (prefers-reduced-motion: reduce) { c { x: 1 } }
             @media print, not screen and (max-width: 10px) { d { x: 1 } }
             @supports not (display: grid) { e { x: 1 } }
             @layer base { f { x: 1 } }",
        );
        assert_eq!(selectors(&s), ["a", "d", "f"]);
    }

    #[test]
    fn nesting_keeps_source_order() {
        let s = sheet(".a, .b { color: red; & .c { x: 1 } &:hover { x: 2 } @media screen { y: 3 } d: 4 }");
        assert_eq!(selectors(&s), [".a,.b", ".a .c,.b .c", ".a:hover,.b:hover", ".a,.b"]);
        assert_eq!(s.rules[0].decls.len(), 2);
    }

    #[test]
    fn keyframes_and_font_face() {
        let s = sheet(
            "@-webkit-keyframes k { to { opacity: 1 } 0%, 50% { opacity: 0 } }
             @font-face { font-family: 'My Font'; src: url(\"f.woff2\") format('woff2'); }
             @import url(x.css);",
        );
        let offsets: Vec<f64> = s.keyframes[0].frames.iter().map(|f| f.0).collect();
        assert_eq!((s.keyframes[0].name.as_str(), offsets), ("k", vec![0.0, 0.5, 1.0]));
        assert_eq!(s.font_faces, [("My Font".to_string(), "f.woff2".to_string())]);
    }

    #[test]
    fn malformed_input_recovers() {
        assert_eq!(selectors(&sheet("} } a { x: 1; ;;: 2; é } b { y: 2")), ["a", "b"]);
        for bad in ["{", "a{b:url(", "\"", "/*", "@media {", "\\", "a { x: \\é"] {
            sheet(bad);
        }
        sheet(&"a{".repeat(20_000));
    }
}
