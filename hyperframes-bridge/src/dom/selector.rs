//! CSS selector parsing and matching.

use super::{Dom, NodeId};

/// A parsed selector list (`a, b > c`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectorList {
    pub selectors: Vec<Selector>,
}

/// One complex selector with its specificity `(ids, classes, tags)`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selector {
    pub text: String,
    pub specificity: (u32, u32, u32),
    /// `Some("before")` / `Some("after")` when the selector targets a pseudo-element.
    pub pseudo_element: Option<String>,
    /// Compounds right-to-left, each with the combinator linking it to the compound on its left.
    compounds: Vec<(Vec<Simple>, char)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Simple {
    Any,
    Tag(String),
    Id(String),
    Class(String),
    Attr { name: String, op: char, value: String, ci: bool },
    Nth { a: i64, b: i64, last: bool, of_type: bool },
    Only { of_type: bool },
    Not(SelectorList),
    Is(SelectorList),
    Has(Vec<(char, Selector)>),
    Root,
    Scope,
    Empty,
    Never,
}

const MAX_DEPTH: usize = 16;

struct P<'a> {
    c: std::iter::Peekable<std::str::Chars<'a>>,
}

impl P<'_> {
    fn ws(&mut self) -> bool {
        let mut any = false;
        while self.c.next_if(|c| c.is_whitespace()).is_some() {
            any = true;
        }
        any
    }

    fn ident(&mut self) -> Option<String> {
        let mut s = String::new();
        while let Some(&c) = self.c.peek() {
            if c == '\\' {
                self.c.next();
                let mut hex = String::new();
                while hex.len() < 6 {
                    let Some(h) = self.c.next_if(char::is_ascii_hexdigit) else { break };
                    hex.push(h);
                }
                if hex.is_empty() {
                    s.push(self.c.next()?);
                } else {
                    self.c.next_if(|c| c.is_whitespace());
                    s.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)?);
                }
            } else if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
                s.push(c);
                self.c.next();
            } else {
                break;
            }
        }
        (!s.is_empty()).then_some(s)
    }

    /// Text inside balanced parentheses; the opening one is already consumed.
    fn parens(&mut self) -> Option<String> {
        let mut depth = 1;
        let mut quote = None;
        let mut s = String::new();
        loop {
            let c = self.c.next()?;
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(s);
                    }
                }
                _ => {}
            }
            s.push(c);
        }
    }

    fn attr(&mut self) -> Option<Simple> {
        self.ws();
        let name = self.ident()?;
        self.ws();
        let mut op = ' ';
        let mut value = String::new();
        let mut ci = false;
        if self.c.peek() != Some(&']') {
            op = self.c.next()?;
            if op != '=' {
                (matches!(op, '~' | '|' | '^' | '$' | '*') && self.c.next()? == '=').then_some(())?;
            }
            self.ws();
            if let Some(q) = self.c.next_if(|c| matches!(c, '"' | '\'')) {
                loop {
                    match self.c.next()? {
                        c if c == q => break,
                        '\\' => value.push(self.c.next()?),
                        c => value.push(c),
                    }
                }
            } else {
                value = self.ident()?;
            }
            self.ws();
            ci = self.c.next_if(|c| matches!(c, 'i' | 'I')).is_some();
            self.ws();
        }
        (self.c.next()? == ']').then_some(Simple::Attr { name, op, value, ci })
    }
}

fn parse_nth(s: &str) -> Option<(i64, i64)> {
    let s: String = s.to_ascii_lowercase().split_whitespace().collect();
    match s.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = s.split_once('n') else { return Some((0, s.parse().ok()?)) };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => a.parse().ok()?,
    };
    Some((a, if b.is_empty() { 0 } else { b.parse().ok()? }))
}

fn split_list(s: &str) -> Vec<String> {
    let (mut depth, mut quote, mut out, mut cur) = (0i32, None, Vec::new(), String::new());
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

impl SelectorList {
    pub fn parse(s: &str) -> Option<SelectorList> {
        Self::parse_at(s, 0)
    }

    fn parse_at(s: &str, depth: usize) -> Option<SelectorList> {
        let selectors = split_list(s).iter().map(|p| Selector::parse_at(p, depth)).collect::<Option<Vec<_>>>()?;
        Some(SelectorList { selectors })
    }

    fn max_specificity(&self) -> (u32, u32, u32) {
        self.selectors.iter().map(|s| s.specificity).max().unwrap_or_default()
    }

    pub fn matches(&self, dom: &Dom, node: NodeId) -> bool {
        self.selectors.iter().any(|s| s.matches(dom, node))
    }

    fn matches_scoped(&self, dom: &Dom, node: NodeId, scope: NodeId) -> bool {
        self.selectors.iter().any(|s| s.pseudo_element.is_none() && s.run(dom, node, scope, 0))
    }
}

impl Selector {
    fn parse_at(s: &str, depth: usize) -> Option<Selector> {
        if depth > MAX_DEPTH {
            return None;
        }
        let text = s.trim();
        let mut p = P { c: text.chars().peekable() };
        let mut out = Selector { text: text.to_string(), ..Self::default() };
        let mut left_to_right: Vec<(Vec<Simple>, char)> = Vec::new();
        let mut comb = ' ';
        loop {
            let simples = out.compound(&mut p, depth)?;
            left_to_right.push((simples, comb));
            let spaced = p.ws();
            match p.c.peek().copied() {
                None => break,
                Some(c @ ('>' | '+' | '~')) => {
                    p.c.next();
                    p.ws();
                    comb = c;
                }
                Some(_) if spaced => comb = ' ',
                Some(_) => return None,
            }
            if out.pseudo_element.is_some() {
                return None;
            }
        }
        left_to_right.reverse();
        out.compounds = left_to_right;
        Some(out)
    }

    fn compound(&mut self, p: &mut P<'_>, depth: usize) -> Option<Vec<Simple>> {
        let mut v = Vec::new();
        while let Some(&c) = p.c.peek() {
            match c {
                '*' => {
                    p.c.next();
                    v.push(Simple::Any);
                }
                '#' => {
                    p.c.next();
                    v.push(Simple::Id(p.ident()?));
                    self.specificity.0 += 1;
                }
                '.' => {
                    p.c.next();
                    v.push(Simple::Class(p.ident()?));
                    self.specificity.1 += 1;
                }
                '[' => {
                    p.c.next();
                    v.push(p.attr()?);
                    self.specificity.1 += 1;
                }
                ':' => {
                    p.c.next();
                    let double = p.c.next_if_eq(&':').is_some();
                    let name = p.ident()?.to_ascii_lowercase();
                    let args = if p.c.next_if_eq(&'(').is_some() { Some(p.parens()?) } else { None };
                    if double || matches!(name.as_str(), "before" | "after" | "first-line" | "first-letter") {
                        self.pseudo_element = Some(name);
                        self.specificity.2 += 1;
                        v.push(Simple::Any);
                    } else {
                        v.push(self.pseudo(&name, args.as_deref(), depth)?);
                    }
                }
                c if c.is_alphabetic() || matches!(c, '_' | '-' | '\\') => {
                    if !v.is_empty() {
                        return None;
                    }
                    v.push(Simple::Tag(p.ident()?.to_ascii_lowercase()));
                    self.specificity.2 += 1;
                }
                _ => break,
            }
        }
        (!v.is_empty()).then_some(v)
    }

    fn pseudo(&mut self, name: &str, args: Option<&str>, depth: usize) -> Option<Simple> {
        let list = |a: Option<&str>| SelectorList::parse_at(a?, depth + 1);
        let nth = |a: i64, b: i64, last: bool, of_type: bool| Simple::Nth { a, b, last, of_type };
        let mut spec = (0, 1, 0);
        let s = match name {
            "root" => Simple::Root,
            "scope" => Simple::Scope,
            "empty" => Simple::Empty,
            "first-child" => nth(0, 1, false, false),
            "last-child" => nth(0, 1, true, false),
            "first-of-type" => nth(0, 1, false, true),
            "last-of-type" => nth(0, 1, true, true),
            "only-child" => Simple::Only { of_type: false },
            "only-of-type" => Simple::Only { of_type: true },
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let (a, b) = parse_nth(args?)?;
                nth(a, b, name.contains("last"), name.ends_with("type"))
            }
            "not" | "is" | "matches" | "where" => {
                let l = list(args)?;
                spec = if name == "where" { (0, 0, 0) } else { l.max_specificity() };
                if name == "not" { Simple::Not(l) } else { Simple::Is(l) }
            }
            "has" => {
                let mut rel = Vec::new();
                for part in split_list(args?) {
                    let part = part.trim();
                    let comb = part.chars().next().filter(|c| matches!(c, '>' | '+' | '~')).unwrap_or(' ');
                    let mut sel = Selector::parse_at(&format!(":scope {part}"), depth + 1)?;
                    sel.specificity.1 -= 1;
                    rel.push((comb, sel));
                }
                spec = rel.iter().map(|r| r.1.specificity).max().unwrap_or_default();
                Simple::Has(rel)
            }
            _ => Simple::Never,
        };
        self.specificity.0 += spec.0;
        self.specificity.1 += spec.1;
        self.specificity.2 += spec.2;
        Some(s)
    }

    /// Rightmost compound's `(id, class, tag)` requirement, for rule indexing.
    pub fn index_key(&self) -> (Option<&str>, Option<&str>, Option<&str>) {
        let mut key = (None, None, None);
        for s in self.compounds.first().map_or(&[][..], |c| c.0.as_slice()) {
            match s {
                Simple::Id(i) => key.0 = Some(i.as_str()),
                Simple::Class(c) => key.1 = Some(c.as_str()),
                Simple::Tag(t) => key.2 = Some(t.as_str()),
                _ => {}
            }
        }
        key
    }

    /// Whether `node` matches, ignoring any pseudo-element part.
    pub fn matches(&self, dom: &Dom, node: NodeId) -> bool {
        self.run(dom, node, 0, 0)
    }

    fn run(&self, dom: &Dom, node: NodeId, scope: NodeId, at: usize) -> bool {
        let Some((simples, comb)) = self.compounds.get(at) else { return true };
        if !dom.is_element(node) || !simples.iter().all(|s| s.matches(dom, node, scope)) {
            return false;
        }
        if at + 1 == self.compounds.len() {
            return true;
        }
        match comb {
            '>' => dom.parent(node).is_some_and(|p| self.run(dom, p, scope, at + 1)),
            '+' => prev_siblings(dom, node).next().is_some_and(|p| self.run(dom, p, scope, at + 1)),
            '~' => prev_siblings(dom, node).any(|p| self.run(dom, p, scope, at + 1)),
            _ => {
                let mut cur = dom.parent(node);
                while let Some(p) = cur {
                    if self.run(dom, p, scope, at + 1) {
                        return true;
                    }
                    cur = dom.parent(p);
                }
                false
            }
        }
    }
}

/// Preceding element siblings, nearest first.
fn prev_siblings(dom: &Dom, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let kids = dom.parent(node).map_or(&[][..], |p| dom.children(p));
    let pos = kids.iter().position(|&c| c == node).unwrap_or(0);
    kids.iter().take(pos).rev().copied().filter(|&c| dom.is_element(c))
}

fn next_siblings(dom: &Dom, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let kids = dom.parent(node).map_or(&[][..], |p| dom.children(p));
    kids.iter().copied().skip_while(move |&c| c != node).skip(1).filter(|&c| dom.is_element(c))
}

impl Simple {
    fn matches(&self, dom: &Dom, n: NodeId, scope: NodeId) -> bool {
        let same = |of_type: bool, m: &NodeId| !of_type || dom.tag(*m) == dom.tag(n);
        match self {
            Self::Any => true,
            Self::Never => false,
            Self::Tag(t) => dom.tag(n) == t,
            Self::Id(i) => dom.attr(n, "id") == Some(i),
            Self::Class(c) => dom.attr(n, "class").is_some_and(|a| a.split_ascii_whitespace().any(|x| x == c)),
            Self::Attr { name, op, value, ci } => dom.attr(n, name).is_some_and(|have| {
                if *op == ' ' {
                    return true;
                }
                let (have, want) = if *ci {
                    (have.to_lowercase(), value.to_lowercase())
                } else {
                    (have.to_string(), value.clone())
                };
                match op {
                    '=' => have == want,
                    '~' => have.split_ascii_whitespace().any(|w| w == want),
                    '|' => have.strip_prefix(&want).is_some_and(|r| r.is_empty() || r.starts_with('-')),
                    _ if want.is_empty() => false,
                    '^' => have.starts_with(&want),
                    '$' => have.ends_with(&want),
                    _ => have.contains(&want),
                }
            }),
            Self::Nth { a, b, last, of_type } => {
                let before = if *last {
                    next_siblings(dom, n).filter(|m| same(*of_type, m)).count()
                } else {
                    prev_siblings(dom, n).filter(|m| same(*of_type, m)).count()
                };
                let d = i64::try_from(before).unwrap_or(i64::MAX - 1) + 1 - b;
                if *a == 0 { d == 0 } else { d % a == 0 && d / a >= 0 }
            }
            Self::Only { of_type } => {
                !prev_siblings(dom, n).chain(next_siblings(dom, n)).any(|m| same(*of_type, &m))
            }
            Self::Not(l) => !l.matches_scoped(dom, n, scope),
            Self::Is(l) => l.matches_scoped(dom, n, scope),
            Self::Has(rel) => rel.iter().any(|(comb, sel)| {
                let within = |m: NodeId| dom.descendants(m).into_iter().any(|c| sel.run(dom, c, n, 0));
                match comb {
                    '+' | '~' => next_siblings(dom, n).any(|m| sel.run(dom, m, n, 0) || within(m)),
                    _ => within(n),
                }
            }),
            Self::Root => dom.tag(n) == "html" || (dom.parent(n) == Some(0) && !has_html(dom)),
            Self::Scope => n == scope,
            Self::Empty => dom.children(n).iter().all(|&c| !dom.is_element(c) && dom.text_content(c).is_empty()),
        }
    }
}

fn has_html(dom: &Dom) -> bool {
    dom.children(0).iter().any(|&c| dom.tag(c) == "html")
}

impl Dom {
    /// Document-order matches among descendants of `scope` (exclusive).
    pub fn query_selector_all(&self, scope: NodeId, selector: &str) -> Vec<NodeId> {
        let Some(list) = SelectorList::parse(selector) else { return Vec::new() };
        self.descendants(scope).into_iter().filter(|&n| list.matches_scoped(self, n, scope)).collect()
    }

    pub fn query_selector(&self, scope: NodeId, selector: &str) -> Option<NodeId> {
        self.query_selector_all(scope, selector).first().copied()
    }

    pub fn matches(&self, node: NodeId, selector: &str) -> bool {
        SelectorList::parse(selector).is_some_and(|l| l.matches_scoped(self, node, node))
    }

    pub fn closest(&self, node: NodeId, selector: &str) -> Option<NodeId> {
        let list = SelectorList::parse(selector)?;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if list.matches_scoped(self, n, node) {
                return Some(n);
            }
            cur = self.parent(n);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching() {
        let d = Dom::parse(
            "<div id=r class='a b'><p>1</p><p class=x data-k='v-1'>2</p><span><i></i></span><p>3</p></div><p>4</p>",
        );
        let c = |s: &str| d.query_selector_all(0, s).len();
        assert_eq!(c("p"), 4);
        assert_eq!(c("#r > p"), 3);
        assert_eq!(c(".a.b p:nth-child(odd)"), 1);
        assert_eq!(c("p:nth-of-type(2)"), 1);
        assert_eq!(c("p.x + span i, #r"), 2);
        assert_eq!(c("p ~ p"), 2);
        assert_eq!(c("[data-k|=v]"), 1);
        assert_eq!(c("[data-k^='v-'][data-k$=\"1\"]"), 1);
        assert_eq!(c("p:not(.x, :last-child)"), 1);
        assert_eq!(c("div:has(> span > i)"), 1);
        assert_eq!(c("span :empty"), 1);
        assert_eq!(c("p:hover"), 0);
        assert_eq!(d.query_selector_all(d.element_by_id("r").unwrap(), ":scope > p").len(), 3);
    }

    #[test]
    fn specificity_and_validity() {
        let s = |s: &str| SelectorList::parse(s).map(|l| l.selectors[0].specificity);
        assert_eq!(s("#a .b p"), Some((1, 1, 1)));
        assert_eq!(s(":where(#a) p:not(.x)"), Some((0, 1, 1)));
        assert_eq!(s("p >"), None);
        assert_eq!(s("a, ,b"), None);
        assert_eq!(s("..a"), None);
        assert_eq!(SelectorList::parse("p::before").unwrap().selectors[0].pseudo_element.as_deref(), Some("before"));
        assert_eq!(s(".w-1\\/2"), Some((0, 1, 0)));
    }
}
