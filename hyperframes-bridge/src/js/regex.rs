//! Backtracking regular expressions over Unicode scalar values.
//!
//! Patterns compile to a small program run with an explicit backtrack stack, so long inputs never
//! recurse. A step budget makes catastrophic patterns report "no match".

const MAX_STEPS: u64 = 2_000_000;
const MAX_PROGRAM: usize = 20_000;
const MAX_NESTING: usize = 64;

/// Capture spans in `char` indices; slot 0 is the whole match.
pub type Captures = Vec<Option<(usize, usize)>>;

#[derive(Clone, Copy, Debug)]
enum Item {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug)]
enum Node {
    Char(char),
    Any,
    Class(Vec<Item>, bool),
    Start,
    End,
    Boundary(bool),
    BackRef(usize),
    NamedRef(String),
    Group(Option<usize>, Box<Node>),
    Look { behind: bool, negate: bool, body: Box<Node> },
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
}

#[derive(Debug)]
enum Inst {
    Char(char),
    Any,
    Class(Vec<Item>, bool),
    Start,
    End,
    Boundary(bool),
    BackRef(usize),
    Save(usize),
    Split(usize, usize),
    Jmp(usize),
    Mark(usize),
    Progress(usize),
    Look { behind: bool, negate: bool, program: Vec<Inst> },
    Match,
}

#[derive(Debug)]
pub struct Regex {
    program: Vec<Inst>,
    groups: usize,
    marks: usize,
    names: Vec<(String, usize)>,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub sticky: bool,
}

enum Back {
    Alt(usize, usize),
    Slot(usize, usize),
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Regex {
    pub fn new(pattern: &str, flags: &str) -> Result<Self, String> {
        if let Some(bad) = flags.chars().find(|c| !"dgimsuy".contains(*c)) {
            return Err(format!("invalid regular expression flag '{bad}'"));
        }
        let mut parser = Parser { chars: pattern.chars().collect(), pos: 0, groups: 0, names: Vec::new(), depth: 0 };
        let node = parser.alternation()?;
        if parser.pos < parser.chars.len() {
            return Err("unmatched ')' in regular expression".into());
        }
        let mut compiler = Compiler { names: &parser.names, marks: 0, size: 0 };
        let mut program = Vec::new();
        compiler.emit(&node, &mut program)?;
        program.push(Inst::Match);
        let marks = compiler.marks;
        Ok(Self {
            program,
            groups: parser.groups,
            marks,
            names: parser.names,
            global: flags.contains('g'),
            ignore_case: flags.contains('i'),
            multiline: flags.contains('m'),
            dot_all: flags.contains('s'),
            sticky: flags.contains('y'),
        })
    }

    /// `(name, capture index)` of named groups.
    pub fn names(&self) -> &[(String, usize)] {
        &self.names
    }

    /// First match at or after `from` (only at `from` when sticky).
    pub fn search(&self, text: &[char], from: usize) -> Option<Captures> {
        let mut steps = MAX_STEPS;
        let last = if self.sticky { from } else { text.len() };
        let empty = self.groups * 2 + 2;
        let mut slots = vec![usize::MAX; empty + self.marks];
        for start in from..=last.min(text.len()) {
            slots.fill(usize::MAX);
            if let Some(end) = self.run(&self.program, text, start, None, &mut slots, &mut steps) {
                slots[0] = start;
                slots[1] = end;
                return Some(
                    slots[..empty]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|p| (p[0] != usize::MAX && p[1] != usize::MAX).then(|| (p[0], p[1])))
                        .collect(),
                );
            }
            if steps == 0 {
                break;
            }
        }
        None
    }

    fn same(&self, a: char, b: char) -> bool {
        a == b || (self.ignore_case && fold(a) == fold(b))
    }

    fn in_class(&self, items: &[Item], c: char) -> bool {
        let test = |c: char| {
            items.iter().any(|item| match *item {
                Item::Range(lo, hi) => (lo..=hi).contains(&c),
                Item::Digit(n) => c.is_ascii_digit() != n,
                Item::Word(n) => is_word(c) != n,
                Item::Space(n) => is_space(c) != n,
            })
        };
        test(c) || (self.ignore_case && (test(fold(c)) || c.to_uppercase().next().is_some_and(test)))
    }

    /// Returns the end position of the first successful path. `must_end` restricts lookbehind.
    fn run(
        &self,
        program: &[Inst],
        text: &[char],
        start: usize,
        must_end: Option<usize>,
        slots: &mut [usize],
        steps: &mut u64,
    ) -> Option<usize> {
        let mut stack: Vec<Back> = Vec::new();
        let (mut pc, mut pos) = (0, start);
        let mark_base = self.groups * 2 + 2;
        loop {
            if *steps == 0 {
                return None;
            }
            *steps -= 1;
            let current = text.get(pos).copied();
            let ok = match program.get(pc)? {
                Inst::Char(c) => current.is_some_and(|x| self.same(*c, x)) && advance(&mut pos),
                Inst::Any => current.is_some_and(|x| self.dot_all || !is_newline(x)) && advance(&mut pos),
                Inst::Class(items, negate) => {
                    current.is_some_and(|x| self.in_class(items, x) != *negate) && advance(&mut pos)
                }
                Inst::Start => pos == 0 || (self.multiline && text.get(pos - 1).copied().is_some_and(is_newline)),
                Inst::End => pos == text.len() || (self.multiline && current.is_some_and(is_newline)),
                Inst::Boundary(negate) => {
                    let before = pos > 0 && text.get(pos - 1).copied().is_some_and(is_word);
                    (before != current.is_some_and(is_word)) != *negate
                }
                Inst::BackRef(group) => {
                    let a = slots.get(group * 2).copied().unwrap_or(usize::MAX);
                    let b = slots.get(group * 2 + 1).copied().unwrap_or(usize::MAX);
                    match text.get(a..b) {
                        Some(part) => {
                            let matched = text
                                .get(pos..pos + part.len())
                                .is_some_and(|t| t.iter().zip(part).all(|(x, y)| self.same(*x, *y)));
                            if matched {
                                pos += part.len();
                            }
                            matched
                        }
                        None => true,
                    }
                }
                Inst::Save(slot) => {
                    let cell = slots.get_mut(*slot)?;
                    stack.push(Back::Slot(*slot, *cell));
                    *cell = pos;
                    true
                }
                Inst::Mark(mark) => {
                    let slot = mark_base + mark;
                    let cell = slots.get_mut(slot)?;
                    stack.push(Back::Slot(slot, *cell));
                    *cell = pos;
                    true
                }
                Inst::Progress(mark) => slots.get(mark_base + mark).copied() != Some(pos),
                Inst::Split(first, second) => {
                    stack.push(Back::Alt(*second, pos));
                    pc = *first;
                    continue;
                }
                Inst::Jmp(target) => {
                    pc = *target;
                    continue;
                }
                Inst::Look { behind, negate, program: sub } => {
                    let saved = slots.to_vec();
                    let found = if *behind {
                        (0..=pos).rev().any(|j| self.run(sub, text, j, Some(pos), slots, steps).is_some())
                    } else {
                        self.run(sub, text, pos, None, slots, steps).is_some()
                    };
                    if found && !*negate {
                        for (i, (new, old)) in slots.iter().zip(&saved).enumerate() {
                            if new != old {
                                stack.push(Back::Slot(i, *old));
                            }
                        }
                    } else {
                        slots.copy_from_slice(&saved);
                    }
                    found != *negate
                }
                Inst::Match => {
                    if must_end.is_none_or(|end| end == pos) {
                        return Some(pos);
                    }
                    false
                }
            };
            if ok {
                pc += 1;
                continue;
            }
            loop {
                match stack.pop()? {
                    Back::Alt(next_pc, next_pos) => {
                        pc = next_pc;
                        pos = next_pos;
                        break;
                    }
                    Back::Slot(slot, old) => *slots.get_mut(slot)? = old,
                }
            }
        }
    }
}

fn advance(pos: &mut usize) -> bool {
    *pos += 1;
    true
}

struct Compiler<'a> {
    names: &'a [(String, usize)],
    marks: usize,
    size: usize,
}

impl Compiler<'_> {
    fn emit(&mut self, node: &Node, out: &mut Vec<Inst>) -> Result<(), String> {
        self.size += 1;
        if self.size > MAX_PROGRAM {
            return Err("regular expression too large".into());
        }
        match node {
            Node::Char(c) => out.push(Inst::Char(*c)),
            Node::Any => out.push(Inst::Any),
            Node::Class(items, negate) => out.push(Inst::Class(items.clone(), *negate)),
            Node::Start => out.push(Inst::Start),
            Node::End => out.push(Inst::End),
            Node::Boundary(negate) => out.push(Inst::Boundary(*negate)),
            Node::BackRef(n) => out.push(Inst::BackRef(*n)),
            Node::NamedRef(name) => {
                let group = self.names.iter().find(|(n, _)| n == name).ok_or("unknown group name")?.1;
                out.push(Inst::BackRef(group));
            }
            Node::Group(None, body) => self.emit(body, out)?,
            Node::Group(Some(n), body) => {
                out.push(Inst::Save(n * 2));
                self.emit(body, out)?;
                out.push(Inst::Save(n * 2 + 1));
            }
            Node::Look { behind, negate, body } => {
                let mut program = Vec::new();
                self.emit(body, &mut program)?;
                program.push(Inst::Match);
                out.push(Inst::Look { behind: *behind, negate: *negate, program });
            }
            Node::Concat(parts) => {
                for part in parts {
                    self.emit(part, out)?;
                }
            }
            Node::Alt(branches) => {
                let mut exits = Vec::new();
                for (i, branch) in branches.iter().enumerate() {
                    if i + 1 == branches.len() {
                        self.emit(branch, out)?;
                    } else {
                        let split = out.len();
                        out.push(Inst::Jmp(0));
                        self.emit(branch, out)?;
                        exits.push(out.len());
                        out.push(Inst::Jmp(0));
                        out[split] = Inst::Split(split + 1, out.len());
                    }
                }
                let end = out.len();
                for exit in exits {
                    out[exit] = Inst::Jmp(end);
                }
            }
            Node::Repeat { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.emit(node, out)?;
                }
                let choose = |body: usize, end: usize| {
                    if *greedy { Inst::Split(body, end) } else { Inst::Split(end, body) }
                };
                match max {
                    None => {
                        let mark = self.marks;
                        self.marks += 1;
                        let split = out.len();
                        out.push(Inst::Jmp(0));
                        out.push(Inst::Mark(mark));
                        self.emit(node, out)?;
                        out.push(Inst::Progress(mark));
                        out.push(Inst::Jmp(split));
                        out[split] = choose(split + 1, out.len());
                    }
                    Some(max) => {
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(out.len());
                            out.push(Inst::Jmp(0));
                            self.emit(node, out)?;
                        }
                        let end = out.len();
                        for split in splits {
                            out[split] = choose(split + 1, end);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    groups: usize,
    names: Vec<(String, usize)>,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        self.pos += usize::from(c.is_some());
        c
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c);
        self.pos += usize::from(hit);
        hit
    }

    fn alternation(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.concat()?];
        while self.eat('|') {
            branches.push(self.concat()?);
        }
        Ok(if branches.len() == 1 { branches.remove(0) } else { Node::Alt(branches) })
    }

    fn concat(&mut self) -> Result<Node, String> {
        let mut parts = Vec::new();
        while !matches!(self.peek(), None | Some('|' | ')')) {
            let atom = self.atom()?;
            parts.push(self.quantified(atom)?);
        }
        Ok(Node::Concat(parts))
    }

    fn number(&mut self) -> Option<u32> {
        let mut value: Option<u32> = None;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            self.pos += 1;
            value = Some(value.unwrap_or(0).saturating_mul(10).saturating_add(d));
        }
        value
    }

    fn braces(&mut self) -> Option<(u32, Option<u32>)> {
        let start = self.pos;
        self.pos += 1;
        if let Some(min) = self.number() {
            let max = if self.eat(',') { self.number() } else { Some(min) };
            if self.eat('}') {
                return Some((min, max));
            }
        }
        self.pos = start;
        None
    }

    fn quantified(&mut self, atom: Node) -> Result<Node, String> {
        let bounds = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => match self.braces() {
                Some(b) => {
                    self.pos -= 1;
                    b
                }
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        self.pos += 1;
        let (min, max) = bounds;
        if min > 1000 || max.is_some_and(|m| m > 1000 || m < min) {
            return Err("unsupported repetition bounds".into());
        }
        let greedy = !self.eat('?');
        Ok(Node::Repeat { node: Box::new(atom), min, max, greedy })
    }

    fn name(&mut self) -> Result<String, String> {
        let mut name = String::new();
        loop {
            match self.bump() {
                Some('>') => return Ok(name),
                Some(c) => name.push(c),
                None => return Err("unterminated group name".into()),
            }
        }
    }

    fn group(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err("regular expression nested too deeply".into());
        }
        let mut capture = None;
        let mut look = None;
        if self.eat('?') {
            match self.bump() {
                Some(':') => {}
                Some('=') => look = Some((false, false)),
                Some('!') => look = Some((false, true)),
                Some('<') => match self.peek() {
                    Some('=') => {
                        self.pos += 1;
                        look = Some((true, false));
                    }
                    Some('!') => {
                        self.pos += 1;
                        look = Some((true, true));
                    }
                    _ => {
                        let name = self.name()?;
                        self.groups += 1;
                        capture = Some(self.groups);
                        self.names.push((name, self.groups));
                    }
                },
                _ => return Err("invalid group".into()),
            }
        } else {
            self.groups += 1;
            capture = Some(self.groups);
        }
        let body = Box::new(self.alternation()?);
        if !self.eat(')') {
            return Err("unterminated group".into());
        }
        self.depth -= 1;
        Ok(match look {
            Some((behind, negate)) => Node::Look { behind, negate, body },
            None => Node::Group(capture, body),
        })
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let part = self.chars.get(self.pos..self.pos + digits)?;
        let value = part.iter().try_fold(0, |v, c| Some(v * 16 + c.to_digit(16)?))?;
        self.pos += digits;
        Some(value)
    }

    fn escape_char(&mut self, c: char) -> char {
        let code = match c {
            'n' => return '\n',
            't' => return '\t',
            'r' => return '\r',
            'f' => return '\u{c}',
            'v' => return '\u{b}',
            '0' => return '\0',
            'x' => self.hex(2),
            'u' if self.eat('{') => {
                let mut v = 0u32;
                while let Some(d) = self.bump().and_then(|c| c.to_digit(16)) {
                    v = v.saturating_mul(16).saturating_add(d);
                }
                Some(v)
            }
            'u' => self.hex(4),
            _ => return c,
        };
        code.and_then(char::from_u32).unwrap_or(c)
    }

    fn class_escape(c: char) -> Option<Item> {
        Some(match c {
            'd' | 'D' => Item::Digit(c == 'D'),
            'w' | 'W' => Item::Word(c == 'W'),
            's' | 'S' => Item::Space(c == 'S'),
            _ => return None,
        })
    }

    fn class(&mut self) -> Result<Node, String> {
        let negate = self.eat('^');
        let mut items = Vec::new();
        loop {
            let c = self.bump().ok_or("unterminated character class")?;
            let lo = match c {
                ']' => return Ok(Node::Class(items, negate)),
                '\\' => {
                    let e = self.bump().ok_or("trailing backslash")?;
                    if let Some(item) = Self::class_escape(e) {
                        items.push(item);
                        continue;
                    }
                    if e == 'b' { '\u{8}' } else { self.escape_char(e) }
                }
                c => c,
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|c| *c != ']') {
                self.pos += 1;
                let mut hi = self.bump().ok_or("unterminated character class")?;
                if hi == '\\' {
                    let e = self.bump().ok_or("trailing backslash")?;
                    hi = self.escape_char(e);
                }
                if hi < lo {
                    return Err("character class range out of order".into());
                }
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
    }

    fn atom(&mut self) -> Result<Node, String> {
        Ok(match self.bump().ok_or("unexpected end of pattern")? {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '[' => self.class()?,
            '(' => self.group()?,
            '*' | '+' | '?' => return Err("nothing to repeat".into()),
            '\\' => {
                let c = self.bump().ok_or("trailing backslash")?;
                if let Some(item) = Self::class_escape(c) {
                    Node::Class(vec![item], false)
                } else if c == 'b' || c == 'B' {
                    Node::Boundary(c == 'B')
                } else if ('1'..='9').contains(&c) {
                    self.pos -= 1;
                    Node::BackRef(self.number().unwrap_or(0).min(10_000) as usize)
                } else if c == 'k' && self.eat('<') {
                    Node::NamedRef(self.name()?)
                } else {
                    Node::Char(self.escape_char(c))
                }
            }
            c => Node::Char(c),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(pattern: &str, flags: &str, text: &str) -> Option<Vec<Option<String>>> {
        let chars: Vec<char> = text.chars().collect();
        let found = Regex::new(pattern, flags).ok()?.search(&chars, 0)?;
        Some(found.into_iter().map(|g| g.map(|(a, b)| chars[a..b].iter().collect())).collect())
    }

    fn whole(pattern: &str, flags: &str, text: &str) -> Option<String> {
        groups(pattern, flags, text)?.into_iter().next()?
    }

    #[test]
    fn greedy_lazy_and_classes() {
        assert_eq!(whole("<.+>", "", "<a><b>").as_deref(), Some("<a><b>"));
        assert_eq!(whole("<.+?>", "", "<a><b>").as_deref(), Some("<a>"));
        assert_eq!(whole(r"[\d.]+px", "", "w: 12.5px").as_deref(), Some("12.5px"));
        assert_eq!(whole(r"a{2,3}", "", "aaaaa").as_deref(), Some("aaa"));
        assert_eq!(whole("a{,2}", "", "a{,2}").as_deref(), Some("a{,2}"));
    }

    #[test]
    fn groups_backrefs_and_lookaround() {
        let g = groups(r"(?<q>['\x22])(.*?)\k<q>", "", "x 'hi' y");
        assert_eq!(g, Some(vec![Some("'hi'".into()), Some("'".into()), Some("hi".into())]));
        assert_eq!(whole(r"(?<=\$)\d+(?!\d)", "", "cost $450!").as_deref(), Some("450"));
        assert_eq!(whole(r"\d+(?=%)", "", "10 20%").as_deref(), Some("20"));
        assert_eq!(whole(r"(a)\1", "i", "xaA").as_deref(), Some("aA"));
    }

    #[test]
    fn anchors_and_flags() {
        assert_eq!(whole("^b$", "", "a\nb"), None);
        assert_eq!(whole("^b$", "m", "a\nb").as_deref(), Some("b"));
        assert_eq!(whole("a.b", "", "a\nb"), None);
        assert_eq!(whole("a.b", "s", "a\nb").as_deref(), Some("a\nb"));
        assert_eq!(whole(r"\bcat\b", "i", "concat CAT").as_deref(), Some("CAT"));
    }

    #[test]
    fn hostile_patterns_terminate() {
        let long = "a".repeat(40) + "!";
        assert_eq!(whole("^(a+)+$", "", &long), None);
        assert_eq!(whole("(a*)*b", "", "aab").as_deref(), Some("aab"));
        let huge = "x".repeat(100_000);
        assert_eq!(whole("(?:x)*", "", &huge).map(|s| s.len()), Some(100_000));
        assert!(Regex::new(&"(".repeat(1000), "").is_err());
        assert!(Regex::new("(", "").is_err());
    }
}
