//! Recursive-descent + precedence-climbing AST parser for JavaScript expressions and ExtendScript.

use std::fmt;

use super::lexer::{Span, Token, TokenKind, tokenize};

const MAX_PARSE_DEPTH: usize = 256;

/// Parsed JavaScript / ExtendScript program.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub stmts: Vec<Stmt>,
}

/// Variable declaration kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarKind {
    Var,
    Let,
    Const,
}

/// Destructuring or simple identifier binding pattern.
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    Ident(String),
    Array(Vec<Option<Pattern>>, Option<Box<Pattern>>),
    Object(Vec<(String, Pattern)>, Option<String>),
}

/// Function parameter with optional default value and rest flag.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub pattern: Pattern,
    pub default: Option<Expr>,
    pub rest: bool,
}

/// Statement AST node.
#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Empty,
    Expr(Expr),
    Block(Vec<Stmt>),
    VarDecl {
        kind: VarKind,
        decls: Vec<(Pattern, Option<Expr>)>,
    },
    FunctionDecl {
        name: String,
        params: Vec<Param>,
        body: Vec<Stmt>,
    },
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    DoWhile {
        body: Box<Stmt>,
        cond: Expr,
    },
    For {
        init: Option<Box<ForInit>>,
        cond: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    ForIn {
        binding: ForBinding,
        object: Expr,
        body: Box<Stmt>,
    },
    ForOf {
        binding: ForBinding,
        iterable: Expr,
        body: Box<Stmt>,
    },
    Switch {
        discriminant: Expr,
        cases: Vec<SwitchCase>,
    },
    Return(Option<Expr>),
    Break,
    Continue,
    Throw(Expr),
    Try {
        try_block: Vec<Stmt>,
        catch_param: Option<Pattern>,
        catch_block: Option<Vec<Stmt>>,
        finally_block: Option<Vec<Stmt>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ForInit {
    VarDecl { kind: VarKind, decls: Vec<(Pattern, Option<Expr>)> },
    Expr(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ForBinding {
    VarDecl { kind: VarKind, pattern: Pattern },
    Target(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwitchCase {
    pub test: Option<Expr>,
    pub consequent: Vec<Stmt>,
}

/// Expression AST node.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    String(String),
    Regex(String, String),
    Bool(bool),
    Null,
    This,
    Ident(String),
    Template {
        quasis: Vec<String>,
        exprs: Vec<Expr>,
    },
    Array(Vec<ArrayElem>),
    Object(Vec<ObjectProp>),
    Function {
        name: Option<String>,
        params: Vec<Param>,
        body: Vec<Stmt>,
    },
    Arrow {
        params: Vec<Param>,
        body: ArrowBody,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Update {
        op: UpdateOp,
        prefix: bool,
        target: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Logical {
        op: LogicalOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Conditional {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Assign {
        op: AssignOp,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    Sequence(Vec<Expr>),
    Member {
        object: Box<Expr>,
        property: MemberProp,
        optional: bool,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<CallArg>,
        optional: bool,
    },
    New {
        callee: Box<Expr>,
        args: Vec<CallArg>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArrayElem {
    Expr(Expr),
    Spread(Expr),
    Hole,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ObjectProp {
    KeyValue { key: PropKey, value: Expr },
    Spread(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropKey {
    Static(String),
    Computed(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArrowBody {
    Expr(Box<Expr>),
    Block(Vec<Stmt>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum MemberProp {
    Ident(String),
    Computed(Box<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CallArg {
    pub expr: Expr,
    pub spread: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Shl,
    Shr,
    UShr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    BitAnd,
    BitXor,
    BitOr,
    In,
    Instanceof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalOp {
    And,
    Or,
    Nullish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    And,
    Or,
    Nullish,
}

/// Parser error with source location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Syntax error at {}: {}", self.span, self.message)
    }
}

/// Lexes and parses JavaScript / ExtendScript source into a [`Program`].
pub fn parse_program(src: &str) -> Result<Program, ParseError> {
    let tokens = tokenize(src).map_err(|e| ParseError { message: e.message, span: e.span })?;
    let mut parser = Parser { tokens, pos: 0, depth: 0 };
    parser.parse_program()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or_else(|| self.tokens.last().expect("EOF token always present"))
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_at(&self, delta: usize) -> &Token {
        self.tokens.get(self.pos + delta).unwrap_or_else(|| self.tokens.last().expect("EOF token always present"))
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek_kind() == kind {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, msg: &str) -> Result<Token, ParseError> {
        if self.peek_kind() == kind {
            Ok(self.bump())
        } else {
            Err(ParseError { message: format!("{msg}, got {:?}", self.peek_kind()), span: self.peek().span })
        }
    }

    fn enter(&mut self) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            return Err(ParseError { message: "Maximum syntax nesting depth exceeded".to_string(), span: self.peek().span });
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    /// Consumes a semicolon if present, or applies JS Automatic Semicolon Insertion (ASI).
    fn consume_semi(&mut self) {
        let _ = self.eat(&TokenKind::Semicolon);
    }

    fn is_at_semi_boundary(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Semicolon | TokenKind::RBrace | TokenKind::Eof) || self.peek().preceded_by_newline
    }

    fn parse_program(&mut self) -> Result<Program, ParseError> {
        let mut stmts = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::Eof) {
            stmts.push(self.parse_stmt()?);
        }
        Ok(Program { stmts })
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.enter()?;
        let res = match self.peek_kind() {
            TokenKind::Semicolon => {
                self.bump();
                Ok(Stmt::Empty)
            }
            TokenKind::LBrace => self.parse_block().map(Stmt::Block),
            TokenKind::Var | TokenKind::Let | TokenKind::Const => self.parse_var_decl_stmt(),
            TokenKind::Function => self.parse_function_decl(),
            TokenKind::If => self.parse_if_stmt(),
            TokenKind::While => self.parse_while_stmt(),
            TokenKind::Do => self.parse_do_while_stmt(),
            TokenKind::For => self.parse_for_stmt(),
            TokenKind::Switch => self.parse_switch_stmt(),
            TokenKind::Return => self.parse_return_stmt(),
            TokenKind::Break => {
                self.bump();
                self.consume_semi();
                Ok(Stmt::Break)
            }
            TokenKind::Continue => {
                self.bump();
                self.consume_semi();
                Ok(Stmt::Continue)
            }
            TokenKind::Throw => {
                self.bump();
                let expr = self.parse_expr()?;
                self.consume_semi();
                Ok(Stmt::Throw(expr))
            }
            TokenKind::Try => self.parse_try_stmt(),
            _ => {
                let expr = self.parse_expr()?;
                self.consume_semi();
                Ok(Stmt::Expr(expr))
            }
        };
        self.leave();
        res
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, ParseError> {
        self.expect(&TokenKind::LBrace, "Expected '{'")?;
        let mut stmts = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
            stmts.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace, "Expected '}'")?;
        Ok(stmts)
    }

    fn parse_var_decl_stmt(&mut self) -> Result<Stmt, ParseError> {
        let (kind, decls) = self.parse_var_decl_inner(true)?;
        self.consume_semi();
        Ok(Stmt::VarDecl { kind, decls })
    }

    #[allow(clippy::type_complexity)]
    fn parse_var_decl_inner(&mut self, allow_in: bool) -> Result<(VarKind, Vec<(Pattern, Option<Expr>)>), ParseError> {
        let kind = match self.bump().kind {
            TokenKind::Var => VarKind::Var,
            TokenKind::Let => VarKind::Let,
            TokenKind::Const => VarKind::Const,
            other => return Err(ParseError { message: format!("Expected var/let/const, got {other:?}"), span: self.peek().span }),
        };
        let mut decls = Vec::new();
        loop {
            let pat = self.parse_pattern()?;
            let init = if self.eat(&TokenKind::Eq) { Some(self.parse_assign_expr(allow_in)?) } else { None };
            decls.push((pat, init));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok((kind, decls))
    }

    fn parse_pattern(&mut self) -> Result<Pattern, ParseError> {
        match self.peek_kind().clone() {
            TokenKind::Ident(name) => {
                self.bump();
                Ok(Pattern::Ident(name))
            }
            TokenKind::LBracket => {
                self.bump();
                let mut elems = Vec::new();
                let mut rest = None;
                while !matches!(self.peek_kind(), TokenKind::RBracket | TokenKind::Eof) {
                    if self.eat(&TokenKind::Comma) {
                        elems.push(None);
                        continue;
                    }
                    if self.eat(&TokenKind::DotDotDot) {
                        rest = Some(Box::new(self.parse_pattern()?));
                        let _ = self.eat(&TokenKind::Comma);
                        break;
                    }
                    elems.push(Some(self.parse_pattern()?));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket, "Expected ']' in array pattern")?;
                Ok(Pattern::Array(elems, rest))
            }
            TokenKind::LBrace => {
                self.bump();
                let mut props = Vec::new();
                let mut rest = None;
                while !matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
                    if self.eat(&TokenKind::DotDotDot) {
                        rest = Some(self.expect_ident()?);
                        let _ = self.eat(&TokenKind::Comma);
                        break;
                    }
                    let key = self.expect_prop_name()?;
                    let pat = if self.eat(&TokenKind::Colon) { self.parse_pattern()? } else { Pattern::Ident(key.clone()) };
                    props.push((key, pat));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace, "Expected '}' in object pattern")?;
                Ok(Pattern::Object(props, rest))
            }
            other => Err(ParseError { message: format!("Expected binding pattern, got {other:?}"), span: self.peek().span }),
        }
    }

    fn parse_function_decl(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::Function, "Expected 'function'")?;
        let name = self.expect_ident()?;
        let params = self.parse_param_list()?;
        let body = self.parse_block()?;
        Ok(Stmt::FunctionDecl { name, params, body })
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, ParseError> {
        self.expect(&TokenKind::LParen, "Expected '('")?;
        let mut params = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RParen | TokenKind::Eof) {
            let rest = self.eat(&TokenKind::DotDotDot);
            let pattern = self.parse_pattern()?;
            let default = if !rest && self.eat(&TokenKind::Eq) { Some(self.parse_assign_expr(true)?) } else { None };
            params.push(Param { pattern, default, rest });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "Expected ')'")?;
        Ok(params)
    }

    fn parse_if_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::If, "Expected 'if'")?;
        self.expect(&TokenKind::LParen, "Expected '(' after 'if'")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Expected ')' after if condition")?;
        let then_branch = Box::new(self.parse_stmt()?);
        let else_branch = if self.eat(&TokenKind::Else) { Some(Box::new(self.parse_stmt()?)) } else { None };
        Ok(Stmt::If { cond, then_branch, else_branch })
    }

    fn parse_while_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::While, "Expected 'while'")?;
        self.expect(&TokenKind::LParen, "Expected '(' after 'while'")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Expected ')' after while condition")?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::While { cond, body })
    }

    fn parse_do_while_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::Do, "Expected 'do'")?;
        let body = Box::new(self.parse_stmt()?);
        self.expect(&TokenKind::While, "Expected 'while' after do body")?;
        self.expect(&TokenKind::LParen, "Expected '(' after 'while'")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Expected ')' after do-while condition")?;
        self.consume_semi();
        Ok(Stmt::DoWhile { body, cond })
    }

    fn parse_for_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::For, "Expected 'for'")?;
        self.expect(&TokenKind::LParen, "Expected '(' after 'for'")?;

        if self.eat(&TokenKind::Semicolon) {
            return self.parse_for_tail(None);
        }

        if matches!(self.peek_kind(), TokenKind::Var | TokenKind::Let | TokenKind::Const) {
            let (kind, mut decls) = self.parse_var_decl_inner(false)?;
            if decls.len() == 1 && decls[0].1.is_none() {
                if self.eat(&TokenKind::In) {
                    let object = self.parse_expr()?;
                    self.expect(&TokenKind::RParen, "Expected ')' after for-in")?;
                    let body = Box::new(self.parse_stmt()?);
                    let pattern = decls.remove(0).0;
                    return Ok(Stmt::ForIn { binding: ForBinding::VarDecl { kind, pattern }, object, body });
                }
                if matches!(self.peek_kind(), TokenKind::Ident(s) if s == "of") {
                    self.bump();
                    let iterable = self.parse_assign_expr(true)?;
                    self.expect(&TokenKind::RParen, "Expected ')' after for-of")?;
                    let body = Box::new(self.parse_stmt()?);
                    let pattern = decls.remove(0).0;
                    return Ok(Stmt::ForOf { binding: ForBinding::VarDecl { kind, pattern }, iterable, body });
                }
            }
            self.expect(&TokenKind::Semicolon, "Expected ';' in for header")?;
            return self.parse_for_tail(Some(Box::new(ForInit::VarDecl { kind, decls })));
        }

        let init_expr = self.parse_expr_with_in(false)?;
        if self.eat(&TokenKind::In) {
            let object = self.parse_expr()?;
            self.expect(&TokenKind::RParen, "Expected ')' after for-in")?;
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::ForIn { binding: ForBinding::Target(init_expr), object, body });
        }
        if matches!(self.peek_kind(), TokenKind::Ident(s) if s == "of") {
            self.bump();
            let iterable = self.parse_assign_expr(true)?;
            self.expect(&TokenKind::RParen, "Expected ')' after for-of")?;
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::ForOf { binding: ForBinding::Target(init_expr), iterable, body });
        }
        self.expect(&TokenKind::Semicolon, "Expected ';' in for header")?;
        self.parse_for_tail(Some(Box::new(ForInit::Expr(init_expr))))
    }

    fn parse_for_tail(&mut self, init: Option<Box<ForInit>>) -> Result<Stmt, ParseError> {
        let cond = if matches!(self.peek_kind(), TokenKind::Semicolon) { None } else { Some(self.parse_expr()?) };
        self.expect(&TokenKind::Semicolon, "Expected second ';' in for header")?;
        let update = if matches!(self.peek_kind(), TokenKind::RParen) { None } else { Some(self.parse_expr()?) };
        self.expect(&TokenKind::RParen, "Expected ')' after for header")?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::For { init, cond, update, body })
    }

    fn parse_switch_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::Switch, "Expected 'switch'")?;
        self.expect(&TokenKind::LParen, "Expected '('")?;
        let discriminant = self.parse_expr()?;
        self.expect(&TokenKind::RParen, "Expected ')'")?;
        self.expect(&TokenKind::LBrace, "Expected '{'")?;
        let mut cases = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
            let test = if self.eat(&TokenKind::Case) {
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::Colon, "Expected ':' after case")?;
                Some(expr)
            } else if self.eat(&TokenKind::Default) {
                self.expect(&TokenKind::Colon, "Expected ':' after default")?;
                None
            } else {
                return Err(ParseError { message: "Expected 'case' or 'default' in switch".to_string(), span: self.peek().span });
            };
            let mut consequent = Vec::new();
            while !matches!(self.peek_kind(), TokenKind::Case | TokenKind::Default | TokenKind::RBrace | TokenKind::Eof) {
                consequent.push(self.parse_stmt()?);
            }
            cases.push(SwitchCase { test, consequent });
        }
        self.expect(&TokenKind::RBrace, "Expected '}' closing switch")?;
        Ok(Stmt::Switch { discriminant, cases })
    }

    fn parse_return_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::Return, "Expected 'return'")?;
        if self.is_at_semi_boundary() {
            self.consume_semi();
            return Ok(Stmt::Return(None));
        }
        let expr = self.parse_expr()?;
        self.consume_semi();
        Ok(Stmt::Return(Some(expr)))
    }

    fn parse_try_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&TokenKind::Try, "Expected 'try'")?;
        let try_block = self.parse_block()?;
        let mut catch_param = None;
        let mut catch_block = None;
        if self.eat(&TokenKind::Catch) {
            if self.eat(&TokenKind::LParen) {
                catch_param = Some(self.parse_pattern()?);
                self.expect(&TokenKind::RParen, "Expected ')' after catch parameter")?;
            }
            catch_block = Some(self.parse_block()?);
        }
        let finally_block = if self.eat(&TokenKind::Finally) { Some(self.parse_block()?) } else { None };
        if catch_block.is_none() && finally_block.is_none() {
            return Err(ParseError { message: "Missing catch or finally after try".to_string(), span: self.peek().span });
        }
        Ok(Stmt::Try { try_block, catch_param, catch_block, finally_block })
    }

    // -----------------------------------------------------------------------
    // Expressions
    // -----------------------------------------------------------------------

    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        self.parse_expr_with_in(true)
    }

    fn parse_expr_with_in(&mut self, allow_in: bool) -> Result<Expr, ParseError> {
        let first = self.parse_assign_expr(allow_in)?;
        if !matches!(self.peek_kind(), TokenKind::Comma) {
            return Ok(first);
        }
        let mut seq = vec![first];
        while self.eat(&TokenKind::Comma) {
            seq.push(self.parse_assign_expr(allow_in)?);
        }
        Ok(Expr::Sequence(seq))
    }

    fn parse_assign_expr(&mut self, allow_in: bool) -> Result<Expr, ParseError> {
        self.enter()?;
        let res = self.parse_assign_expr_inner(allow_in);
        self.leave();
        res
    }

    fn parse_assign_expr_inner(&mut self, allow_in: bool) -> Result<Expr, ParseError> {
        // Single-identifier arrow function: `x => ...`
        if let TokenKind::Ident(name) = self.peek_kind().clone()
            && self.peek_at(1).kind == TokenKind::Arrow
            && !self.peek_at(1).preceded_by_newline
        {
            self.bump();
            self.bump();
            let body = self.parse_arrow_body()?;
            return Ok(Expr::Arrow { params: vec![Param { pattern: Pattern::Ident(name), default: None, rest: false }], body });
        }

        // Parenthesized arrow function: `(...) => ...`
        if matches!(self.peek_kind(), TokenKind::LParen)
            && let Some(params) = self.try_parse_arrow_params()
        {
            let body = self.parse_arrow_body()?;
            return Ok(Expr::Arrow { params, body });
        }

        let left = self.parse_conditional_expr(allow_in)?;
        let assign_op = match self.peek_kind() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::Add),
            TokenKind::MinusEq => Some(AssignOp::Sub),
            TokenKind::StarEq => Some(AssignOp::Mul),
            TokenKind::SlashEq => Some(AssignOp::Div),
            TokenKind::PercentEq => Some(AssignOp::Rem),
            TokenKind::StarStarEq => Some(AssignOp::Pow),
            TokenKind::AmpEq => Some(AssignOp::BitAnd),
            TokenKind::PipeEq => Some(AssignOp::BitOr),
            TokenKind::CaretEq => Some(AssignOp::BitXor),
            TokenKind::ShlEq => Some(AssignOp::Shl),
            TokenKind::ShrEq => Some(AssignOp::Shr),
            TokenKind::UShrEq => Some(AssignOp::UShr),
            TokenKind::AmpAmpEq => Some(AssignOp::And),
            TokenKind::PipePipeEq => Some(AssignOp::Or),
            TokenKind::QuestionQuestionEq => Some(AssignOp::Nullish),
            _ => None,
        };
        if let Some(op) = assign_op {
            self.bump();
            let value = self.parse_assign_expr(allow_in)?;
            return Ok(Expr::Assign { op, target: Box::new(left), value: Box::new(value) });
        }
        Ok(left)
    }

    fn try_parse_arrow_params(&mut self) -> Option<Vec<Param>> {
        let saved = self.pos;
        if let Ok(params) = self.parse_param_list()
            && self.peek_kind() == &TokenKind::Arrow
            && !self.peek().preceded_by_newline
        {
            self.bump(); // consume `=>`
            return Some(params);
        }
        self.pos = saved;
        None
    }

    fn parse_arrow_body(&mut self) -> Result<ArrowBody, ParseError> {
        if matches!(self.peek_kind(), TokenKind::LBrace) {
            Ok(ArrowBody::Block(self.parse_block()?))
        } else {
            Ok(ArrowBody::Expr(Box::new(self.parse_assign_expr(true)?)))
        }
    }

    fn parse_conditional_expr(&mut self, allow_in: bool) -> Result<Expr, ParseError> {
        let cond = self.parse_binary_expr(1, allow_in)?;
        if self.eat(&TokenKind::Question) {
            let then_expr = self.parse_assign_expr(true)?;
            self.expect(&TokenKind::Colon, "Expected ':' in ternary expression")?;
            let else_expr = self.parse_assign_expr(allow_in)?;
            return Ok(Expr::Conditional { cond: Box::new(cond), then_expr: Box::new(then_expr), else_expr: Box::new(else_expr) });
        }
        Ok(cond)
    }

    fn parse_binary_expr(&mut self, min_prec: u8, allow_in: bool) -> Result<Expr, ParseError> {
        let mut left = self.parse_unary_expr()?;
        while let Some((prec, right_assoc, op)) = self.peek_infix_op(allow_in) {
            if prec < min_prec {
                break;
            }
            self.bump();
            let next_min = if right_assoc { prec } else { prec + 1 };
            let right = self.parse_binary_expr(next_min, allow_in)?;
            left = match op {
                InfixOp::Binary(bop) => Expr::Binary { op: bop, left: Box::new(left), right: Box::new(right) },
                InfixOp::Logical(lop) => Expr::Logical { op: lop, left: Box::new(left), right: Box::new(right) },
            };
        }
        Ok(left)
    }

    fn peek_infix_op(&self, allow_in: bool) -> Option<(u8, bool, InfixOp)> {
        match self.peek_kind() {
            TokenKind::QuestionQuestion => Some((1, false, InfixOp::Logical(LogicalOp::Nullish))),
            TokenKind::PipePipe => Some((2, false, InfixOp::Logical(LogicalOp::Or))),
            TokenKind::AmpAmp => Some((3, false, InfixOp::Logical(LogicalOp::And))),
            TokenKind::Pipe => Some((4, false, InfixOp::Binary(BinaryOp::BitOr))),
            TokenKind::Caret => Some((5, false, InfixOp::Binary(BinaryOp::BitXor))),
            TokenKind::Amp => Some((6, false, InfixOp::Binary(BinaryOp::BitAnd))),
            TokenKind::EqEq => Some((7, false, InfixOp::Binary(BinaryOp::Eq))),
            TokenKind::BangEq => Some((7, false, InfixOp::Binary(BinaryOp::Ne))),
            TokenKind::EqEqEq => Some((7, false, InfixOp::Binary(BinaryOp::StrictEq))),
            TokenKind::BangEqEq => Some((7, false, InfixOp::Binary(BinaryOp::StrictNe))),
            TokenKind::Lt => Some((8, false, InfixOp::Binary(BinaryOp::Lt))),
            TokenKind::Le => Some((8, false, InfixOp::Binary(BinaryOp::Le))),
            TokenKind::Gt => Some((8, false, InfixOp::Binary(BinaryOp::Gt))),
            TokenKind::Ge => Some((8, false, InfixOp::Binary(BinaryOp::Ge))),
            TokenKind::In if allow_in => Some((8, false, InfixOp::Binary(BinaryOp::In))),
            TokenKind::Instanceof => Some((8, false, InfixOp::Binary(BinaryOp::Instanceof))),
            TokenKind::Shl => Some((9, false, InfixOp::Binary(BinaryOp::Shl))),
            TokenKind::Shr => Some((9, false, InfixOp::Binary(BinaryOp::Shr))),
            TokenKind::UShr => Some((9, false, InfixOp::Binary(BinaryOp::UShr))),
            TokenKind::Plus => Some((10, false, InfixOp::Binary(BinaryOp::Add))),
            TokenKind::Minus => Some((10, false, InfixOp::Binary(BinaryOp::Sub))),
            TokenKind::Star => Some((11, false, InfixOp::Binary(BinaryOp::Mul))),
            TokenKind::Slash => Some((11, false, InfixOp::Binary(BinaryOp::Div))),
            TokenKind::Percent => Some((11, false, InfixOp::Binary(BinaryOp::Rem))),
            TokenKind::StarStar => Some((12, true, InfixOp::Binary(BinaryOp::Pow))),
            _ => None,
        }
    }

    fn parse_unary_expr(&mut self) -> Result<Expr, ParseError> {
        let unary_op = match self.peek_kind() {
            TokenKind::Minus => Some(UnaryOp::Neg),
            TokenKind::Plus => Some(UnaryOp::Pos),
            TokenKind::Bang => Some(UnaryOp::Not),
            TokenKind::Tilde => Some(UnaryOp::BitNot),
            TokenKind::Typeof => Some(UnaryOp::Typeof),
            TokenKind::Void => Some(UnaryOp::Void),
            TokenKind::Delete => Some(UnaryOp::Delete),
            _ => None,
        };
        if let Some(op) = unary_op {
            self.bump();
            let expr = self.parse_unary_expr()?;
            return Ok(Expr::Unary { op, expr: Box::new(expr) });
        }
        if self.eat(&TokenKind::PlusPlus) {
            let target = self.parse_unary_expr()?;
            return Ok(Expr::Update { op: UpdateOp::Inc, prefix: true, target: Box::new(target) });
        }
        if self.eat(&TokenKind::MinusMinus) {
            let target = self.parse_unary_expr()?;
            return Ok(Expr::Update { op: UpdateOp::Dec, prefix: true, target: Box::new(target) });
        }
        self.parse_postfix_expr()
    }

    fn parse_postfix_expr(&mut self) -> Result<Expr, ParseError> {
        let expr = self.parse_lhs_expr(true)?;
        if !self.peek().preceded_by_newline {
            if self.eat(&TokenKind::PlusPlus) {
                return Ok(Expr::Update { op: UpdateOp::Inc, prefix: false, target: Box::new(expr) });
            }
            if self.eat(&TokenKind::MinusMinus) {
                return Ok(Expr::Update { op: UpdateOp::Dec, prefix: false, target: Box::new(expr) });
            }
        }
        Ok(expr)
    }

    fn parse_lhs_expr(&mut self, allow_call: bool) -> Result<Expr, ParseError> {
        let mut expr = if self.eat(&TokenKind::New) {
            let callee = self.parse_lhs_expr(false)?;
            let args = if matches!(self.peek_kind(), TokenKind::LParen) { self.parse_call_args()? } else { Vec::new() };
            Expr::New { callee: Box::new(callee), args }
        } else {
            self.parse_primary_expr()?
        };

        loop {
            match self.peek_kind() {
                TokenKind::Dot => {
                    self.bump();
                    let name = self.expect_prop_name()?;
                    expr = Expr::Member { object: Box::new(expr), property: MemberProp::Ident(name), optional: false };
                }
                TokenKind::QuestionDot => {
                    self.bump();
                    if matches!(self.peek_kind(), TokenKind::LBracket) {
                        self.bump();
                        let index = self.parse_expr()?;
                        self.expect(&TokenKind::RBracket, "Expected ']'")?;
                        expr = Expr::Member { object: Box::new(expr), property: MemberProp::Computed(Box::new(index)), optional: true };
                    } else if allow_call && matches!(self.peek_kind(), TokenKind::LParen) {
                        let args = self.parse_call_args()?;
                        expr = Expr::Call { callee: Box::new(expr), args, optional: true };
                    } else {
                        let name = self.expect_prop_name()?;
                        expr = Expr::Member { object: Box::new(expr), property: MemberProp::Ident(name), optional: true };
                    }
                }
                TokenKind::LBracket => {
                    self.bump();
                    let index = self.parse_expr()?;
                    self.expect(&TokenKind::RBracket, "Expected ']'")?;
                    expr = Expr::Member { object: Box::new(expr), property: MemberProp::Computed(Box::new(index)), optional: false };
                }
                TokenKind::LParen if allow_call => {
                    let args = self.parse_call_args()?;
                    expr = Expr::Call { callee: Box::new(expr), args, optional: false };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    fn parse_call_args(&mut self) -> Result<Vec<CallArg>, ParseError> {
        self.expect(&TokenKind::LParen, "Expected '('")?;
        let mut args = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RParen | TokenKind::Eof) {
            let spread = self.eat(&TokenKind::DotDotDot);
            let expr = self.parse_assign_expr(true)?;
            args.push(CallArg { expr, spread });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "Expected ')'")?;
        Ok(args)
    }

    fn parse_primary_expr(&mut self) -> Result<Expr, ParseError> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Number(n) => {
                self.bump();
                Ok(Expr::Number(n))
            }
            TokenKind::String(s) => {
                self.bump();
                Ok(Expr::String(s))
            }
            TokenKind::Regex(pat, flags) => {
                self.bump();
                Ok(Expr::Regex(pat, flags))
            }
            TokenKind::TemplateNoSub(s) => {
                self.bump();
                Ok(Expr::Template { quasis: vec![s], exprs: Vec::new() })
            }
            TokenKind::TemplateHead(head) => {
                self.bump();
                let mut quasis = vec![head];
                let mut exprs = Vec::new();
                loop {
                    exprs.push(self.parse_expr()?);
                    match self.bump().kind {
                        TokenKind::TemplateMiddle(mid) => quasis.push(mid),
                        TokenKind::TemplateTail(tail) => {
                            quasis.push(tail);
                            break;
                        }
                        other => {
                            return Err(ParseError {
                                message: format!("Expected template continuation, got {other:?}"),
                                span: self.peek().span,
                            });
                        }
                    }
                }
                Ok(Expr::Template { quasis, exprs })
            }
            TokenKind::True => {
                self.bump();
                Ok(Expr::Bool(true))
            }
            TokenKind::False => {
                self.bump();
                Ok(Expr::Bool(false))
            }
            TokenKind::Null => {
                self.bump();
                Ok(Expr::Null)
            }
            TokenKind::This => {
                self.bump();
                Ok(Expr::This)
            }
            TokenKind::Ident(name) => {
                self.bump();
                Ok(Expr::Ident(name))
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "Expected ')'")?;
                Ok(inner)
            }
            TokenKind::LBracket => self.parse_array_literal(),
            TokenKind::LBrace => self.parse_object_literal(),
            TokenKind::Function => self.parse_function_expr(),
            _ => Err(ParseError { message: format!("Unexpected token {:?}", tok.kind), span: tok.span }),
        }
    }

    fn parse_array_literal(&mut self) -> Result<Expr, ParseError> {
        self.expect(&TokenKind::LBracket, "Expected '['")?;
        let mut elems = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RBracket | TokenKind::Eof) {
            if self.eat(&TokenKind::Comma) {
                elems.push(ArrayElem::Hole);
                continue;
            }
            if self.eat(&TokenKind::DotDotDot) {
                elems.push(ArrayElem::Spread(self.parse_assign_expr(true)?));
            } else {
                elems.push(ArrayElem::Expr(self.parse_assign_expr(true)?));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket, "Expected ']'")?;
        Ok(Expr::Array(elems))
    }

    fn parse_object_literal(&mut self) -> Result<Expr, ParseError> {
        self.expect(&TokenKind::LBrace, "Expected '{'")?;
        let mut props = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RBrace | TokenKind::Eof) {
            if self.eat(&TokenKind::DotDotDot) {
                props.push(ObjectProp::Spread(self.parse_assign_expr(true)?));
            } else {
                let (key, shorthand_ident) = if self.eat(&TokenKind::LBracket) {
                    let expr = self.parse_assign_expr(true)?;
                    self.expect(&TokenKind::RBracket, "Expected ']'")?;
                    (PropKey::Computed(expr), None)
                } else {
                    match self.peek_kind().clone() {
                        TokenKind::String(s) => {
                            self.bump();
                            (PropKey::Static(s), None)
                        }
                        TokenKind::Number(n) => {
                            self.bump();
                            (PropKey::Static(format_js_num_key(n)), None)
                        }
                        TokenKind::Ident(s) => {
                            self.bump();
                            (PropKey::Static(s.clone()), Some(s))
                        }
                        _ => {
                            let s = self.expect_prop_name()?;
                            (PropKey::Static(s), None)
                        }
                    }
                };

                let value = if self.eat(&TokenKind::Colon) {
                    self.parse_assign_expr(true)?
                } else if matches!(self.peek_kind(), TokenKind::LParen) {
                    // Method shorthand: `{ foo(x) { return x; } }`
                    let params = self.parse_param_list()?;
                    let body = self.parse_block()?;
                    Expr::Function { name: None, params, body }
                } else if let Some(ident) = shorthand_ident {
                    Expr::Ident(ident)
                } else {
                    return Err(ParseError { message: "Expected ':' in object literal".to_string(), span: self.peek().span });
                };
                props.push(ObjectProp::KeyValue { key, value });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace, "Expected '}'")?;
        Ok(Expr::Object(props))
    }

    fn parse_function_expr(&mut self) -> Result<Expr, ParseError> {
        self.expect(&TokenKind::Function, "Expected 'function'")?;
        let name = if let TokenKind::Ident(n) = self.peek_kind().clone() {
            self.bump();
            Some(n)
        } else {
            None
        };
        let params = self.parse_param_list()?;
        let body = self.parse_block()?;
        Ok(Expr::Function { name, params, body })
    }

    fn expect_ident(&mut self) -> Result<String, ParseError> {
        match self.bump() {
            Token { kind: TokenKind::Ident(s), .. } => Ok(s),
            other => Err(ParseError { message: format!("Expected identifier, got {:?}", other.kind), span: other.span }),
        }
    }

    fn expect_prop_name(&mut self) -> Result<String, ParseError> {
        let tok = self.bump();
        let name = match tok.kind {
            TokenKind::Ident(s) | TokenKind::String(s) => s,
            TokenKind::Var => "var".to_string(),
            TokenKind::Let => "let".to_string(),
            TokenKind::Const => "const".to_string(),
            TokenKind::Function => "function".to_string(),
            TokenKind::Return => "return".to_string(),
            TokenKind::If => "if".to_string(),
            TokenKind::Else => "else".to_string(),
            TokenKind::For => "for".to_string(),
            TokenKind::While => "while".to_string(),
            TokenKind::Do => "do".to_string(),
            TokenKind::Break => "break".to_string(),
            TokenKind::Continue => "continue".to_string(),
            TokenKind::Try => "try".to_string(),
            TokenKind::Catch => "catch".to_string(),
            TokenKind::Finally => "finally".to_string(),
            TokenKind::Throw => "throw".to_string(),
            TokenKind::New => "new".to_string(),
            TokenKind::Typeof => "typeof".to_string(),
            TokenKind::Void => "void".to_string(),
            TokenKind::Delete => "delete".to_string(),
            TokenKind::In => "in".to_string(),
            TokenKind::Instanceof => "instanceof".to_string(),
            TokenKind::Switch => "switch".to_string(),
            TokenKind::Case => "case".to_string(),
            TokenKind::Default => "default".to_string(),
            TokenKind::This => "this".to_string(),
            TokenKind::True => "true".to_string(),
            TokenKind::False => "false".to_string(),
            TokenKind::Null => "null".to_string(),
            other => return Err(ParseError { message: format!("Expected property name, got {other:?}"), span: tok.span }),
        };
        Ok(name)
    }
}

enum InfixOp {
    Binary(BinaryOp),
    Logical(LogicalOp),
}

fn format_js_num_key(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}
