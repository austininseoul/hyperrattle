//! Lexical analyzer for JavaScript expressions and ExtendScript (`.jsx`).

use std::fmt;

/// Source location of a token or syntax error (1-based line and column).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub line: u32,
    pub col: u32,
    pub offset: usize,
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

/// Token emitted by [`Lexer`].
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub preceded_by_newline: bool,
}

/// All JavaScript / ExtendScript token variants.
#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    // Literals & identifiers
    Number(f64),
    String(String),
    Regex(String, String),
    TemplateNoSub(String),
    TemplateHead(String),
    TemplateMiddle(String),
    TemplateTail(String),
    Ident(String),

    // Keywords
    Var,
    Let,
    Const,
    Function,
    Return,
    If,
    Else,
    For,
    While,
    Do,
    Break,
    Continue,
    Try,
    Catch,
    Finally,
    Throw,
    New,
    Typeof,
    Void,
    Delete,
    In,
    Instanceof,
    Switch,
    Case,
    Default,
    This,
    True,
    False,
    Null,

    // Punctuators
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Dot,
    DotDotDot,
    QuestionDot,
    Comma,
    Semicolon,
    Colon,
    Question,
    QuestionQuestion,
    Arrow,

    // Operators
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Percent,
    PlusPlus,
    MinusMinus,
    Bang,
    Tilde,
    Lt,
    Le,
    Gt,
    Ge,
    EqEq,
    EqEqEq,
    BangEq,
    BangEqEq,
    AmpAmp,
    PipePipe,
    Amp,
    Pipe,
    Caret,
    Shl,
    Shr,
    UShr,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    StarStarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    UShrEq,
    AmpAmpEq,
    PipePipeEq,
    QuestionQuestionEq,

    Eof,
}

/// Lexer error with line/column location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexError {
    pub message: String,
    pub span: Span,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Lex error at {}: {}", self.span, self.message)
    }
}

/// Tokenizes JavaScript / ExtendScript source code into a flat token stream ending with [`TokenKind::Eof`].
pub fn tokenize(src: &str) -> Result<Vec<Token>, LexError> {
    Lexer::new(src).tokenize_all()
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: u32,
    col: u32,
    /// Nested `{` depths inside `${ ... }` template interpolations.
    template_brace_stack: Vec<usize>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, bytes: src.as_bytes(), pos: 0, line: 1, col: 1, template_brace_stack: Vec::new() }
    }

    fn span(&self) -> Span {
        Span { line: self.line, col: self.col, offset: self.pos }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, delta: usize) -> Option<u8> {
        self.bytes.get(self.pos + delta).copied()
    }

    fn bump_byte(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(b)
    }

    fn bump_char(&mut self) -> Option<char> {
        let ch = self.src[self.pos..].chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn tokenize_all(&mut self) -> Result<Vec<Token>, LexError> {
        let mut tokens = Vec::with_capacity(self.src.len() / 4 + 8);
        // Strip UTF-8 BOM if present.
        if self.src.starts_with('\u{FEFF}') {
            self.pos += '\u{FEFF}'.len_utf8();
        }
        loop {
            let had_newline = self.skip_whitespace_and_comments()?;
            let span = self.span();
            let Some(b) = self.peek() else {
                tokens.push(Token { kind: TokenKind::Eof, span, preceded_by_newline: had_newline });
                break;
            };

            let kind = match b {
                b'0'..=b'9' => self.lex_number(span)?,
                b'.' if matches!(self.peek_at(1), Some(b'0'..=b'9')) => self.lex_number(span)?,
                b'\'' | b'"' => self.lex_string(b, span)?,
                b'`' => {
                    self.bump_byte();
                    self.lex_template_chunk(true, span)?
                }
                b'{' => {
                    self.bump_byte();
                    if let Some(depth) = self.template_brace_stack.last_mut() {
                        *depth += 1;
                    }
                    TokenKind::LBrace
                }
                b'}' => {
                    self.bump_byte();
                    if let Some(depth) = self.template_brace_stack.last_mut() {
                        if *depth == 0 {
                            self.template_brace_stack.pop();
                            self.lex_template_chunk(false, span)?
                        } else {
                            *depth -= 1;
                            TokenKind::RBrace
                        }
                    } else {
                        TokenKind::RBrace
                    }
                }
                b'(' => {
                    self.bump_byte();
                    TokenKind::LParen
                }
                b')' => {
                    self.bump_byte();
                    TokenKind::RParen
                }
                b'[' => {
                    self.bump_byte();
                    TokenKind::LBracket
                }
                b']' => {
                    self.bump_byte();
                    TokenKind::RBracket
                }
                b',' => {
                    self.bump_byte();
                    TokenKind::Comma
                }
                b';' => {
                    self.bump_byte();
                    TokenKind::Semicolon
                }
                b':' => {
                    self.bump_byte();
                    TokenKind::Colon
                }
                b'~' => {
                    self.bump_byte();
                    TokenKind::Tilde
                }
                b'.' => {
                    self.bump_byte();
                    if self.peek() == Some(b'.') && self.peek_at(1) == Some(b'.') {
                        self.bump_byte();
                        self.bump_byte();
                        TokenKind::DotDotDot
                    } else {
                        TokenKind::Dot
                    }
                }
                b'?' => {
                    self.bump_byte();
                    if self.peek() == Some(b'?') {
                        self.bump_byte();
                        if self.peek() == Some(b'=') {
                            self.bump_byte();
                            TokenKind::QuestionQuestionEq
                        } else {
                            TokenKind::QuestionQuestion
                        }
                    } else if self.peek() == Some(b'.') && !matches!(self.peek_at(1), Some(b'0'..=b'9')) {
                        self.bump_byte();
                        TokenKind::QuestionDot
                    } else {
                        TokenKind::Question
                    }
                }
                b'+' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'+') => {
                            self.bump_byte();
                            TokenKind::PlusPlus
                        }
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::PlusEq
                        }
                        _ => TokenKind::Plus,
                    }
                }
                b'-' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'-') => {
                            self.bump_byte();
                            TokenKind::MinusMinus
                        }
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::MinusEq
                        }
                        _ => TokenKind::Minus,
                    }
                }
                b'*' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'*') => {
                            self.bump_byte();
                            if self.peek() == Some(b'=') {
                                self.bump_byte();
                                TokenKind::StarStarEq
                            } else {
                                TokenKind::StarStar
                            }
                        }
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::StarEq
                        }
                        _ => TokenKind::Star,
                    }
                }
                b'/' => {
                    if can_start_regex(tokens.last().map(|t| &t.kind)) {
                        self.lex_regex(span)?
                    } else {
                        self.bump_byte();
                        if self.peek() == Some(b'=') {
                            self.bump_byte();
                            TokenKind::SlashEq
                        } else {
                            TokenKind::Slash
                        }
                    }
                }
                b'%' => {
                    self.bump_byte();
                    if self.peek() == Some(b'=') {
                        self.bump_byte();
                        TokenKind::PercentEq
                    } else {
                        TokenKind::Percent
                    }
                }
                b'!' => {
                    self.bump_byte();
                    if self.peek() == Some(b'=') {
                        self.bump_byte();
                        if self.peek() == Some(b'=') {
                            self.bump_byte();
                            TokenKind::BangEqEq
                        } else {
                            TokenKind::BangEq
                        }
                    } else {
                        TokenKind::Bang
                    }
                }
                b'=' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'=') => {
                            self.bump_byte();
                            if self.peek() == Some(b'=') {
                                self.bump_byte();
                                TokenKind::EqEqEq
                            } else {
                                TokenKind::EqEq
                            }
                        }
                        Some(b'>') => {
                            self.bump_byte();
                            TokenKind::Arrow
                        }
                        _ => TokenKind::Eq,
                    }
                }
                b'<' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::Le
                        }
                        Some(b'<') => {
                            self.bump_byte();
                            if self.peek() == Some(b'=') {
                                self.bump_byte();
                                TokenKind::ShlEq
                            } else {
                                TokenKind::Shl
                            }
                        }
                        _ => TokenKind::Lt,
                    }
                }
                b'>' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::Ge
                        }
                        Some(b'>') => {
                            self.bump_byte();
                            match self.peek() {
                                Some(b'>') => {
                                    self.bump_byte();
                                    if self.peek() == Some(b'=') {
                                        self.bump_byte();
                                        TokenKind::UShrEq
                                    } else {
                                        TokenKind::UShr
                                    }
                                }
                                Some(b'=') => {
                                    self.bump_byte();
                                    TokenKind::ShrEq
                                }
                                _ => TokenKind::Shr,
                            }
                        }
                        _ => TokenKind::Gt,
                    }
                }
                b'&' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'&') => {
                            self.bump_byte();
                            if self.peek() == Some(b'=') {
                                self.bump_byte();
                                TokenKind::AmpAmpEq
                            } else {
                                TokenKind::AmpAmp
                            }
                        }
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::AmpEq
                        }
                        _ => TokenKind::Amp,
                    }
                }
                b'|' => {
                    self.bump_byte();
                    match self.peek() {
                        Some(b'|') => {
                            self.bump_byte();
                            if self.peek() == Some(b'=') {
                                self.bump_byte();
                                TokenKind::PipePipeEq
                            } else {
                                TokenKind::PipePipe
                            }
                        }
                        Some(b'=') => {
                            self.bump_byte();
                            TokenKind::PipeEq
                        }
                        _ => TokenKind::Pipe,
                    }
                }
                b'^' => {
                    self.bump_byte();
                    if self.peek() == Some(b'=') {
                        self.bump_byte();
                        TokenKind::CaretEq
                    } else {
                        TokenKind::Caret
                    }
                }
                _ => {
                    if let Some(ch) = self.peek_char()
                        && is_ident_start(ch)
                    {
                        self.lex_ident_or_keyword()
                    } else {
                        let ch = self.bump_char().unwrap_or('\0');
                        return Err(LexError { message: format!("Unexpected character '{ch}'"), span });
                    }
                }
            };

            tokens.push(Token { kind, span, preceded_by_newline: had_newline });
        }
        Ok(tokens)
    }

    fn skip_whitespace_and_comments(&mut self) -> Result<bool, LexError> {
        let mut had_newline = false;
        loop {
            while let Some(ch) = self.peek_char() {
                if ch == '\n' || ch == '\r' || ch == '\u{2028}' || ch == '\u{2029}' {
                    had_newline = true;
                    self.bump_char();
                } else if ch.is_whitespace() {
                    self.bump_char();
                } else {
                    break;
                }
            }
            if self.peek() == Some(b'/') && self.peek_at(1) == Some(b'/') {
                self.bump_byte();
                self.bump_byte();
                while let Some(ch) = self.peek_char() {
                    if ch == '\n' || ch == '\r' {
                        break;
                    }
                    self.bump_char();
                }
                continue;
            }
            if self.peek() == Some(b'/') && self.peek_at(1) == Some(b'*') {
                let start = self.span();
                self.bump_byte();
                self.bump_byte();
                let mut closed = false;
                while let Some(ch) = self.bump_char() {
                    if ch == '\n' || ch == '\r' {
                        had_newline = true;
                    }
                    if ch == '*' && self.peek() == Some(b'/') {
                        self.bump_byte();
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return Err(LexError { message: "Unterminated block comment".to_string(), span: start });
                }
                continue;
            }
            break;
        }
        Ok(had_newline)
    }

    fn lex_number(&mut self, span: Span) -> Result<TokenKind, LexError> {
        let start = self.pos;
        if self.peek() == Some(b'0') {
            match self.peek_at(1) {
                Some(b'x' | b'X') => {
                    self.bump_byte();
                    self.bump_byte();
                    let mut raw = String::new();
                    while let Some(b) = self.peek() {
                        if b.is_ascii_hexdigit() {
                            raw.push(b as char);
                            self.bump_byte();
                        } else if b == b'_' {
                            self.bump_byte();
                        } else {
                            break;
                        }
                    }
                    if raw.is_empty() {
                        return Err(LexError { message: "Invalid hex number literal".to_string(), span });
                    }
                    let val = u64::from_str_radix(&raw, 16)
                        .map(|v| v as f64)
                        .map_err(|_| LexError { message: format!("Hex literal overflow: 0x{raw}"), span })?;
                    return Ok(TokenKind::Number(val));
                }
                Some(b'b' | b'B') => {
                    self.bump_byte();
                    self.bump_byte();
                    let mut raw = String::new();
                    while let Some(b) = self.peek() {
                        if b == b'0' || b == b'1' {
                            raw.push(b as char);
                            self.bump_byte();
                        } else if b == b'_' {
                            self.bump_byte();
                        } else {
                            break;
                        }
                    }
                    if raw.is_empty() {
                        return Err(LexError { message: "Invalid binary number literal".to_string(), span });
                    }
                    let val = u64::from_str_radix(&raw, 2)
                        .map(|v| v as f64)
                        .map_err(|_| LexError { message: format!("Binary literal overflow: 0b{raw}"), span })?;
                    return Ok(TokenKind::Number(val));
                }
                Some(b'o' | b'O') => {
                    self.bump_byte();
                    self.bump_byte();
                    let mut raw = String::new();
                    while let Some(b) = self.peek() {
                        if (b'0'..=b'7').contains(&b) {
                            raw.push(b as char);
                            self.bump_byte();
                        } else if b == b'_' {
                            self.bump_byte();
                        } else {
                            break;
                        }
                    }
                    if raw.is_empty() {
                        return Err(LexError { message: "Invalid octal number literal".to_string(), span });
                    }
                    let val = u64::from_str_radix(&raw, 8)
                        .map(|v| v as f64)
                        .map_err(|_| LexError { message: format!("Octal literal overflow: 0o{raw}"), span })?;
                    return Ok(TokenKind::Number(val));
                }
                _ => {}
            }
        }

        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.bump_byte();
            } else {
                break;
            }
        }
        if self.peek() == Some(b'.') && self.peek_at(1) != Some(b'.') {
            self.bump_byte();
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.bump_byte();
                } else {
                    break;
                }
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump_byte();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump_byte();
            }
            let exp_start = self.pos;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.bump_byte();
                } else {
                    break;
                }
            }
            if self.pos == exp_start {
                return Err(LexError { message: "Expected exponent digits in number literal".to_string(), span });
            }
        }

        let cleaned: String = self.src[start..self.pos].chars().filter(|&c| c != '_').collect();
        let val: f64 = cleaned.parse().map_err(|_| LexError { message: format!("Invalid number literal '{cleaned}'"), span })?;
        Ok(TokenKind::Number(val))
    }

    fn lex_regex(&mut self, span: Span) -> Result<TokenKind, LexError> {
        self.bump_byte(); // opening '/'
        let mut pattern = String::new();
        let mut in_class = false;
        let mut closed = false;
        while let Some(ch) = self.bump_char() {
            match ch {
                '\\' => {
                    pattern.push(ch);
                    if let Some(esc) = self.bump_char() {
                        pattern.push(esc);
                    } else {
                        return Err(LexError { message: "Unterminated regex escape".to_string(), span });
                    }
                }
                '[' => {
                    in_class = true;
                    pattern.push(ch);
                }
                ']' => {
                    in_class = false;
                    pattern.push(ch);
                }
                '/' if !in_class => {
                    closed = true;
                    break;
                }
                '\n' | '\r' => {
                    return Err(LexError { message: "Unterminated regex literal".to_string(), span });
                }
                _ => pattern.push(ch),
            }
        }
        if !closed {
            return Err(LexError { message: "Unterminated regex literal".to_string(), span });
        }
        let mut flags = String::new();
        while let Some(ch) = self.peek_char() {
            if ch.is_ascii_alphabetic() {
                flags.push(ch);
                self.bump_char();
            } else {
                break;
            }
        }
        Ok(TokenKind::Regex(pattern, flags))
    }

    fn lex_string(&mut self, quote: u8, span: Span) -> Result<TokenKind, LexError> {
        self.bump_byte(); // opening quote
        let mut out = String::new();
        while let Some(ch) = self.bump_char() {
            if ch as u32 == quote as u32 {
                return Ok(TokenKind::String(out));
            }
            if ch == '\\' {
                self.lex_escape(&mut out, span)?;
            } else if ch == '\n' || ch == '\r' {
                return Err(LexError { message: "Unterminated string literal".to_string(), span });
            } else {
                out.push(ch);
            }
        }
        Err(LexError { message: "Unterminated string literal".to_string(), span })
    }

    fn lex_template_chunk(&mut self, is_start: bool, span: Span) -> Result<TokenKind, LexError> {
        let mut out = String::new();
        while let Some(ch) = self.bump_char() {
            match ch {
                '`' => {
                    return Ok(if is_start { TokenKind::TemplateNoSub(out) } else { TokenKind::TemplateTail(out) });
                }
                '$' if self.peek() == Some(b'{') => {
                    self.bump_byte(); // '{'
                    self.template_brace_stack.push(0);
                    return Ok(if is_start { TokenKind::TemplateHead(out) } else { TokenKind::TemplateMiddle(out) });
                }
                '\\' => {
                    self.lex_escape(&mut out, span)?;
                }
                '\r' => {
                    if self.peek() == Some(b'\n') {
                        self.bump_byte();
                    }
                    out.push('\n');
                }
                _ => out.push(ch),
            }
        }
        Err(LexError { message: "Unterminated template literal".to_string(), span })
    }

    fn lex_escape(&mut self, out: &mut String, span: Span) -> Result<(), LexError> {
        let Some(esc) = self.bump_char() else {
            return Err(LexError { message: "Unexpected EOF in escape sequence".to_string(), span });
        };
        match esc {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            '`' => out.push('`'),
            '0' => out.push('\0'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000C}'),
            'v' => out.push('\u{000B}'),
            '\n' => {} // line continuation
            '\r' => {
                if self.peek() == Some(b'\n') {
                    self.bump_byte();
                }
            }
            'x' => {
                let code = self.read_hex_digits(2, span)?;
                if let Some(c) = char::from_u32(code) {
                    out.push(c);
                }
            }
            'u' => {
                if self.peek() == Some(b'{') {
                    self.bump_byte();
                    let mut hex = String::new();
                    while let Some(c) = self.bump_char() {
                        if c == '}' {
                            break;
                        }
                        hex.push(c);
                    }
                    let code = u32::from_str_radix(&hex, 16)
                        .map_err(|_| LexError { message: format!("Invalid unicode escape \\u{{{hex}}}"), span })?;
                    let c = char::from_u32(code).ok_or_else(|| LexError { message: format!("Invalid unicode scalar {code:#x}"), span })?;
                    out.push(c);
                } else {
                    let code = self.read_hex_digits(4, span)?;
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
            }
            other => out.push(other),
        }
        Ok(())
    }

    fn read_hex_digits(&mut self, count: usize, span: Span) -> Result<u32, LexError> {
        let mut hex = String::with_capacity(count);
        for _ in 0..count {
            let Some(c) = self.bump_char() else {
                return Err(LexError { message: "Truncated hex escape".to_string(), span });
            };
            if !c.is_ascii_hexdigit() {
                return Err(LexError { message: format!("Invalid hex digit '{c}' in escape"), span });
            }
            hex.push(c);
        }
        u32::from_str_radix(&hex, 16).map_err(|_| LexError { message: format!("Invalid hex escape '{hex}'"), span })
    }

    fn lex_ident_or_keyword(&mut self) -> TokenKind {
        let start = self.pos;
        while let Some(ch) = self.peek_char() {
            if is_ident_continue(ch) {
                self.bump_char();
            } else {
                break;
            }
        }
        let s = &self.src[start..self.pos];
        match s {
            "var" => TokenKind::Var,
            "let" => TokenKind::Let,
            "const" => TokenKind::Const,
            "function" => TokenKind::Function,
            "return" => TokenKind::Return,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "for" => TokenKind::For,
            "while" => TokenKind::While,
            "do" => TokenKind::Do,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "finally" => TokenKind::Finally,
            "throw" => TokenKind::Throw,
            "new" => TokenKind::New,
            "typeof" => TokenKind::Typeof,
            "void" => TokenKind::Void,
            "delete" => TokenKind::Delete,
            "in" => TokenKind::In,
            "instanceof" => TokenKind::Instanceof,
            "switch" => TokenKind::Switch,
            "case" => TokenKind::Case,
            "default" => TokenKind::Default,
            "this" => TokenKind::This,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "null" => TokenKind::Null,
            _ => TokenKind::Ident(s.to_string()),
        }
    }
}

#[inline]
fn can_start_regex(prev: Option<&TokenKind>) -> bool {
    !matches!(
        prev,
        Some(
            TokenKind::Ident(_)
                | TokenKind::Number(_)
                | TokenKind::String(_)
                | TokenKind::Regex(_, _)
                | TokenKind::TemplateNoSub(_)
                | TokenKind::TemplateTail(_)
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::True
                | TokenKind::False
                | TokenKind::Null
                | TokenKind::This
                | TokenKind::PlusPlus
                | TokenKind::MinusMinus
        )
    )
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphabetic()
}

#[inline]
fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphanumeric()
}
