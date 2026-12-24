//! Tokenizer.
use std::rc::Rc;

use super::value::JsError;

#[derive(Clone, Debug)]
pub enum Tok {
    Num(f64),
    Str(Rc<str>),
    Template(Rc<TemplateTok>),
    Regex(Rc<str>, Rc<str>),
    Ident(Rc<str>),
    Private(Rc<str>),
    P(&'static str),
    Eof,
}

#[derive(Debug)]
pub struct TemplateTok {
    pub cooked: Vec<Rc<str>>,
    pub raw: Vec<Rc<str>>,
    pub exprs: Vec<Rc<[Token]>>,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
    /// Preceded by a line terminator.
    pub nl: bool,
    /// For opening brackets: index of the matching closing token.
    pub close: usize,
}

/// Longest first within each leading character.
const PUNCTS: [&str; 57] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&",
    "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "{", "}", "(", ")",
    "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".",
];

const MAX_TEMPLATE_DEPTH: u32 = 32;

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    line: u32,
    template_depth: u32,
}

pub fn tokenize(src: &str) -> Result<Rc<[Token]>, JsError> {
    let mut lx = Lexer { src, pos: 0, line: 1, template_depth: 0 };
    if src.starts_with("#!") {
        lx.skip_line();
    }
    lx.tokens(false)
}

pub fn is_ident_start(c: char) -> bool {
    c == '$' || c == '_' || c.is_alphabetic()
}

fn is_ident_part(c: char) -> bool {
    is_ident_start(c) || c.is_numeric() || c == '\u{200d}' || c == '\u{200c}'
}

impl Lexer<'_> {
    fn err(&self, msg: &str) -> JsError {
        JsError::new(format!("SyntaxError: {msg} (line {})", self.line))
    }
    fn rest(&self) -> &str {
        self.src.get(self.pos..).unwrap_or("")
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }
    fn skip_line(&mut self) {
        while self.peek().is_some_and(|c| !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')) {
            self.bump();
        }
    }
    /// Skips whitespace and comments; true when a newline was crossed.
    fn trivia(&mut self) -> Result<bool, JsError> {
        let start = self.line;
        loop {
            let rest = self.rest();
            if rest.starts_with("//") || rest.starts_with("<!--") {
                self.skip_line();
            } else if rest.starts_with("/*") {
                let Some(end) = rest.find("*/") else { return Err(self.err("Unterminated comment")) };
                let stop = self.pos + end + 2;
                while self.pos < stop {
                    self.bump();
                }
            } else if self.peek().is_some_and(|c| c.is_whitespace() || c == '\u{feff}') {
                self.bump();
            } else {
                return Ok(self.line != start);
            }
        }
    }

    /// `in_template`: stop at the unmatched `}` that ends a `${}` substitution.
    fn tokens(&mut self, in_template: bool) -> Result<Rc<[Token]>, JsError> {
        let mut out: Vec<Token> = Vec::new();
        let mut open: Vec<(usize, bool)> = Vec::new();
        let mut regex_ok = true;
        loop {
            let nl = self.trivia()?;
            let line = self.line;
            let Some(c) = self.peek() else {
                if in_template {
                    return Err(self.err("Unterminated template literal"));
                }
                break;
            };
            let mut next_regex = false;
            let tok = if c.is_ascii_digit()
                || (c == '.' && self.rest().chars().nth(1).is_some_and(|d| d.is_ascii_digit()))
            {
                Tok::Num(self.number()?)
            } else if is_ident_start(c) || c == '\\' {
                let name = self.ident();
                if name.is_empty() {
                    return Err(self.err("Unexpected character '\\'"));
                }
                let after_dot = matches!(out.last(), Some(Token { tok: Tok::P("." | "?."), .. }));
                next_regex = !after_dot
                    && matches!(
                        name,
                        "return" | "typeof" | "case" | "in" | "of" | "do" | "else" | "void" | "delete" | "throw"
                            | "new" | "instanceof" | "yield" | "await"
                    );
                Tok::Ident(Rc::from(name))
            } else if c == '#' {
                self.bump();
                Tok::Private(Rc::from(format!("@@#{}", self.ident())))
            } else if c == '"' || c == '\'' {
                Tok::Str(self.string(c)?)
            } else if c == '`' {
                self.template()?
            } else if c == '/' && regex_ok {
                self.regex()?
            } else {
                let rest = self.rest();
                let Some(mut p) = PUNCTS.iter().copied().find(|p| rest.starts_with(p)) else {
                    return Err(self.err(&format!("Unexpected character '{c}'")));
                };
                if p == "?." && rest.chars().nth(2).is_some_and(|d| d.is_ascii_digit()) {
                    p = "?";
                }
                if p == "}" && in_template && open.is_empty() {
                    self.pos += 1;
                    break;
                }
                self.pos += p.len();
                next_regex = true;
                match p {
                    "(" | "[" | "{" => {
                        let control = p == "("
                            && matches!(out.last(), Some(Token { tok: Tok::Ident(n), .. })
                                if matches!(&**n, "if" | "while" | "for"));
                        open.push((out.len(), control));
                    }
                    ")" | "]" | "}" => {
                        let Some((at, control)) = open.pop() else {
                            return Err(self.err(&format!("Unexpected token '{p}'")));
                        };
                        let close = out.len();
                        if let Some(t) = out.get_mut(at) {
                            t.close = close;
                        }
                        next_regex = control || (p == "}" && self.newline_ahead());
                    }
                    "++" | "--" => next_regex = regex_ok,
                    _ => {}
                }
                Tok::P(p)
            };
            regex_ok = next_regex;
            out.push(Token { tok, line, nl, close: 0 });
        }
        if !open.is_empty() {
            return Err(self.err("Unexpected end of input"));
        }
        out.push(Token { tok: Tok::Eof, line: self.line, nl: true, close: 0 });
        Ok(out.into())
    }

    fn newline_ahead(&self) -> bool {
        self.rest().chars().take_while(|c| c.is_whitespace()).any(|c| c == '\n')
    }

    fn ident(&mut self) -> &str {
        let start = self.pos;
        while self.peek().is_some_and(is_ident_part) {
            self.bump();
        }
        self.src.get(start..self.pos).unwrap_or("")
    }

    fn number(&mut self) -> Result<f64, JsError> {
        let bytes = self.src.as_bytes();
        let radix = match bytes.get(self.pos + 1) {
            Some(b'x' | b'X') => 16,
            Some(b'o' | b'O') => 8,
            Some(b'b' | b'B') => 2,
            _ => 10,
        };
        if radix != 10 && bytes.get(self.pos) == Some(&b'0') {
            self.pos += 2;
            let mut n = 0.0;
            while let Some(c) = self.peek() {
                if let Some(d) = c.to_digit(radix) {
                    n = n * f64::from(radix) + f64::from(d);
                } else if c != '_' {
                    break;
                }
                self.pos += 1;
            }
            if self.peek() == Some('n') {
                self.pos += 1;
            }
            return Ok(n);
        }
        let start = self.pos;
        let digits = |p: &mut usize| {
            while bytes.get(*p).is_some_and(|b| b.is_ascii_digit() || *b == b'_') {
                *p += 1;
            }
        };
        let mut p = self.pos;
        digits(&mut p);
        if bytes.get(p) == Some(&b'.') {
            p += 1;
            digits(&mut p);
        }
        if matches!(bytes.get(p), Some(b'e' | b'E')) {
            let mut q = p + 1;
            if matches!(bytes.get(q), Some(b'+' | b'-')) {
                q += 1;
            }
            if bytes.get(q).is_some_and(u8::is_ascii_digit) {
                digits(&mut q);
                p = q;
            }
        }
        self.pos = p;
        let text = self.src.get(start..p).unwrap_or("").replace('_', "");
        if self.peek() == Some('n') {
            self.pos += 1;
        }
        text.parse().map_err(|_| self.err("Invalid number"))
    }

    fn hex(&mut self, count: usize) -> Option<u32> {
        let text = self.rest().get(..count)?;
        let v = u32::from_str_radix(text, 16).ok()?;
        self.pos += count;
        Some(v)
    }

    fn unicode_escape(&mut self) -> Option<char> {
        if self.peek() == Some('{') {
            let end = self.rest().find('}')?;
            let v = u32::from_str_radix(self.rest().get(1..end)?, 16).ok()?;
            self.pos += end + 1;
            return char::from_u32(v);
        }
        let hi = self.hex(4)?;
        if (0xD800..0xDC00).contains(&hi) && self.rest().starts_with("\\u") {
            let save = self.pos;
            self.pos += 2;
            if let Some(lo) = self.hex(4).filter(|lo| (0xDC00..0xE000).contains(lo)) {
                return char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00));
            }
            self.pos = save;
        }
        Some(char::from_u32(hi).unwrap_or('\u{fffd}'))
    }

    fn escape(&mut self, out: &mut String) -> Result<(), JsError> {
        let Some(c) = self.bump() else { return Err(self.err("Unterminated string")) };
        match c {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '0' => out.push('\0'),
            '\r' => {
                if self.peek() == Some('\n') {
                    self.bump();
                }
            }
            '\n' | '\u{2028}' | '\u{2029}' => {}
            'x' => match self.hex(2).and_then(char::from_u32) {
                Some(c) => out.push(c),
                None => return Err(self.err("Invalid hexadecimal escape sequence")),
            },
            'u' => match self.unicode_escape() {
                Some(c) => out.push(c),
                None => return Err(self.err("Invalid Unicode escape sequence")),
            },
            c => out.push(c),
        }
        Ok(())
    }

    fn string(&mut self, quote: char) -> Result<Rc<str>, JsError> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.bump() {
                None | Some('\n') => return Err(self.err("Invalid or unexpected token (unterminated string)")),
                Some('\\') => self.escape(&mut out)?,
                Some(c) if c == quote => return Ok(out.into()),
                Some(c) => out.push(c),
            }
        }
    }

    fn regex(&mut self) -> Result<Tok, JsError> {
        self.bump();
        let start = self.pos;
        let mut in_class = false;
        loop {
            match self.bump() {
                None | Some('\n') => return Err(self.err("Invalid regular expression: missing /")),
                Some('\\') => {
                    self.bump();
                }
                Some('[') => in_class = true,
                Some(']') => in_class = false,
                Some('/') if !in_class => break,
                Some(_) => {}
            }
        }
        let body = Rc::from(self.src.get(start..self.pos - 1).unwrap_or(""));
        Ok(Tok::Regex(body, Rc::from(self.ident())))
    }

    fn template(&mut self) -> Result<Tok, JsError> {
        self.bump();
        self.template_depth += 1;
        if self.template_depth > MAX_TEMPLATE_DEPTH {
            return Err(self.err("Template literals nested too deeply"));
        }
        let mut t = TemplateTok { cooked: Vec::new(), raw: Vec::new(), exprs: Vec::new() };
        let mut cooked = String::new();
        let mut start = self.pos;
        loop {
            let at = self.pos;
            match self.bump() {
                None => return Err(self.err("Unterminated template literal")),
                Some('\\') => self.escape(&mut cooked)?,
                Some('`') => {
                    t.cooked.push(cooked.into());
                    t.raw.push(Rc::from(self.src.get(start..at).unwrap_or("")));
                    self.template_depth -= 1;
                    return Ok(Tok::Template(Rc::new(t)));
                }
                Some('$') if self.peek() == Some('{') => {
                    self.bump();
                    t.cooked.push(std::mem::take(&mut cooked).into());
                    t.raw.push(Rc::from(self.src.get(start..at).unwrap_or("")));
                    t.exprs.push(self.tokens(true)?);
                    start = self.pos;
                }
                Some(c) => cooked.push(c),
            }
        }
    }
}
