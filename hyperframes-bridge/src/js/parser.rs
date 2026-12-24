//! Recursive-descent parser.
use std::collections::HashMap;
use std::rc::Rc;

use super::ast::*;
use super::lexer::{Tok, Token, tokenize};
use super::value::{JsError, STACK_LIMIT, stack_addr};

const MAX_CHAIN: usize = 2000;

/// Identifier interner shared by every script of a realm.
pub struct Names {
    list: Vec<Rc<str>>,
    map: HashMap<Rc<str>, Sym>,
}

impl Default for Names {
    fn default() -> Self {
        let mut n = Self { list: Vec::new(), map: HashMap::new() };
        for w in WELL_KNOWN {
            n.intern(&Rc::from(w));
        }
        n
    }
}

impl Names {
    pub fn intern(&mut self, s: &Rc<str>) -> Sym {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = self.list.len() as Sym;
        self.list.push(s.clone());
        self.map.insert(s.clone(), id);
        id
    }
    pub fn lookup(&self, s: &str) -> Option<Sym> {
        self.map.get(s).copied()
    }
    pub fn name(&self, s: Sym) -> Rc<str> {
        self.list.get(s as usize).cloned().unwrap_or_else(|| Rc::from(""))
    }
}

pub struct Program {
    pub body: Block,
    pub vars: Vec<Sym>,
}

#[derive(Default)]
struct FnCtx {
    vars: Vec<Sym>,
    uses_this: bool,
    uses_args: bool,
    uses_super: bool,
}

#[derive(Clone, Copy, Default)]
struct FnFlags {
    arrow: bool,
    is_async: bool,
    is_gen: bool,
}

struct Parser<'a> {
    toks: Rc<[Token]>,
    pos: usize,
    names: &'a mut Names,
    fns: Vec<FnCtx>,
    /// Functions and classes parsed so far; detects closures inside loops.
    closures: usize,
    no_in: bool,
    base: usize,
}

type P<T> = Result<T, JsError>;

pub fn parse(src: &str, names: &mut Names, stack_base: usize) -> P<Program> {
    let toks = tokenize(src)?;
    let mut p =
        Parser { toks, pos: 0, names, fns: vec![FnCtx::default()], closures: 0, no_in: false, base: stack_base };
    let body = p.block_until_end()?;
    let vars = p.fns.pop().map(|f| f.vars).unwrap_or_default();
    Ok(Program { body, vars })
}

fn reserved(s: &str) -> bool {
    matches!(
        s,
        "break" | "case" | "catch" | "class" | "const" | "continue" | "debugger" | "default" | "delete" | "do"
            | "else" | "export" | "extends" | "finally" | "for" | "function" | "if" | "import" | "in" | "instanceof"
            | "new" | "return" | "super" | "switch" | "this" | "throw" | "try" | "typeof" | "var" | "void" | "while"
            | "with" | "null" | "true" | "false" | "enum"
    )
}

fn binary_op(t: &Tok, no_in: bool) -> Option<(u8, Result<BinOp, LogicOp>)> {
    use BinOp::*;
    Some(match t {
        Tok::P(p) => match *p {
            "??" => (1, Err(LogicOp::Nullish)),
            "||" => (2, Err(LogicOp::Or)),
            "&&" => (3, Err(LogicOp::And)),
            "|" => (4, Ok(BitOr)),
            "^" => (5, Ok(BitXor)),
            "&" => (6, Ok(BitAnd)),
            "==" => (7, Ok(Eq)),
            "!=" => (7, Ok(Ne)),
            "===" => (7, Ok(StrictEq)),
            "!==" => (7, Ok(StrictNe)),
            "<" => (8, Ok(Lt)),
            ">" => (8, Ok(Gt)),
            "<=" => (8, Ok(Le)),
            ">=" => (8, Ok(Ge)),
            "<<" => (9, Ok(Shl)),
            ">>" => (9, Ok(Shr)),
            ">>>" => (9, Ok(UShr)),
            "+" => (10, Ok(Add)),
            "-" => (10, Ok(Sub)),
            "*" => (11, Ok(Mul)),
            "/" => (11, Ok(Div)),
            "%" => (11, Ok(Rem)),
            "**" => (12, Ok(Pow)),
            _ => return None,
        },
        Tok::Ident(n) => match &**n {
            "instanceof" => (8, Ok(InstanceOf)),
            "in" if !no_in => (8, Ok(In)),
            _ => return None,
        },
        _ => return None,
    })
}

fn assign_op(p: &str) -> Option<Result<BinOp, LogicOp>> {
    use BinOp::*;
    Some(match p {
        "+=" => Ok(Add),
        "-=" => Ok(Sub),
        "*=" => Ok(Mul),
        "/=" => Ok(Div),
        "%=" => Ok(Rem),
        "**=" => Ok(Pow),
        "<<=" => Ok(Shl),
        ">>=" => Ok(Shr),
        ">>>=" => Ok(UShr),
        "&=" => Ok(BitAnd),
        "|=" => Ok(BitOr),
        "^=" => Ok(BitXor),
        "&&=" => Err(LogicOp::And),
        "||=" => Err(LogicOp::Or),
        "??=" => Err(LogicOp::Nullish),
        _ => return None,
    })
}

/// Gives anonymous functions and classes the name of the binding they initialise.
fn name_value(e: &mut Expr, name: &Rc<str>) {
    match e {
        Expr::Func(f) => {
            if let Some(f) = Rc::get_mut(f).filter(|f| f.name.is_empty()) {
                f.name = name.clone();
            }
        }
        Expr::Class(c) => {
            if let Some(c) = Rc::get_mut(c).filter(|c| c.display.is_empty()) {
                c.display = name.clone();
            }
        }
        _ => {}
    }
}

impl Parser<'_> {
    fn tok(&self) -> &Tok {
        self.peek_at(0)
    }
    fn peek_at(&self, n: usize) -> &Tok {
        self.toks.get(self.pos + n).map_or(&Tok::Eof, |t| &t.tok)
    }
    fn line(&self) -> u32 {
        self.toks.get(self.pos).or(self.toks.last()).map_or(0, |t| t.line)
    }
    fn nl(&self) -> bool {
        self.toks.get(self.pos).is_none_or(|t| t.nl)
    }
    fn err<T>(&self, msg: &str) -> P<T> {
        Err(JsError::new(format!("SyntaxError: {msg} (line {})", self.line())))
    }
    fn unexpected<T>(&self) -> P<T> {
        match self.tok() {
            Tok::Eof => self.err("Unexpected end of input"),
            Tok::P(p) => self.err(&format!("Unexpected token '{p}'")),
            Tok::Ident(n) => self.err(&format!("Unexpected identifier '{n}'")),
            Tok::Str(_) | Tok::Template(_) => self.err("Unexpected string"),
            Tok::Num(_) => self.err("Unexpected number"),
            _ => self.err("Unexpected token"),
        }
    }
    fn is(&self, p: &str) -> bool {
        matches!(self.tok(), Tok::P(q) if *q == p)
    }
    fn is_at(&self, n: usize, p: &str) -> bool {
        matches!(self.peek_at(n), Tok::P(q) if *q == p)
    }
    fn kw(&self, w: &str) -> bool {
        matches!(self.tok(), Tok::Ident(n) if &**n == w)
    }
    fn eat(&mut self, p: &str) -> bool {
        let hit = self.is(p);
        self.pos += usize::from(hit);
        hit
    }
    fn eat_kw(&mut self, w: &str) -> bool {
        let hit = self.kw(w);
        self.pos += usize::from(hit);
        hit
    }
    fn expect(&mut self, p: &str) -> P<()> {
        if self.eat(p) { Ok(()) } else { self.unexpected() }
    }
    fn semi(&mut self) -> P<()> {
        if self.eat(";") || self.is("}") || self.nl() || matches!(self.tok(), Tok::Eof) {
            Ok(())
        } else {
            self.unexpected()
        }
    }
    fn guard(&self) -> P<()> {
        if self.base.abs_diff(stack_addr()) > STACK_LIMIT { self.err("Program nested too deeply") } else { Ok(()) }
    }
    fn ctx(&mut self, f: impl FnOnce(&mut FnCtx)) {
        if let Some(c) = self.fns.last_mut() {
            f(c);
        }
    }
    fn binding_name(&mut self) -> P<Rc<str>> {
        match self.tok() {
            Tok::Ident(n) if !reserved(n) => {
                let n = n.clone();
                self.pos += 1;
                Ok(n)
            }
            _ => self.unexpected(),
        }
    }
    fn binding(&mut self) -> P<Sym> {
        let n = self.binding_name()?;
        Ok(self.names.intern(&n))
    }

    // Statements

    fn block_until_end(&mut self) -> P<Block> {
        let mut b = Block::default();
        while !matches!(self.tok(), Tok::Eof) && !self.is("}") {
            self.item(&mut b)?;
        }
        if self.is("}") && self.fns.len() == 1 && self.pos + 1 >= self.toks.len() {
            return self.unexpected();
        }
        Ok(b)
    }
    fn block(&mut self) -> P<Block> {
        self.expect("{")?;
        let mut b = Block::default();
        while !self.eat("}") {
            if matches!(self.tok(), Tok::Eof) {
                return self.unexpected();
            }
            self.item(&mut b)?;
        }
        Ok(b)
    }

    /// One statement or declaration appended to `b`.
    fn item(&mut self, b: &mut Block) -> P<()> {
        if self.kw("export") {
            self.pos += 1;
            return self.export(b);
        }
        let is_async = self.kw("async")
            && matches!(self.peek_at(1), Tok::Ident(n) if &**n == "function")
            && self.toks.get(self.pos + 1).is_some_and(|t| !t.nl);
        if is_async || self.kw("function") {
            self.pos += usize::from(is_async);
            let f = self.function(is_async, true)?;
            let sym = self.names.intern(&f.name);
            b.funcs.push((sym, Rc::new(f)));
            b.scoped = true;
            return Ok(());
        }
        let s = self.stmt()?;
        match &s.kind {
            StmtKind::Empty => return Ok(()),
            StmtKind::Decl(DeclKind::Let | DeclKind::Const, _) | StmtKind::Class(_) => b.scoped = true,
            _ => {}
        }
        b.stmts.push(s);
        Ok(())
    }

    fn export(&mut self, b: &mut Block) -> P<()> {
        let line = self.line();
        if self.eat_kw("default") {
            if self.kw("function") || self.kw("class") || self.kw("async") {
                let named = matches!(self.peek_at(1), Tok::Ident(_));
                if named {
                    return self.item(b);
                }
            }
            let e = self.assign()?;
            b.stmts.push(Stmt { kind: StmtKind::Expr(e), line });
            return self.semi();
        }
        if self.is("{") || self.is("*") {
            return self.skip_module_clause();
        }
        self.item(b)
    }
    fn skip_module_clause(&mut self) -> P<()> {
        while !self.is(";") && !matches!(self.tok(), Tok::Eof) {
            let done = matches!(self.tok(), Tok::Str(_));
            let brace = self.is("{");
            self.pos = if brace { self.toks.get(self.pos).map_or(self.pos, |t| t.close) + 1 } else { self.pos + 1 };
            if done || (brace && !self.kw("from")) {
                break;
            }
        }
        self.semi()
    }
    fn import(&mut self) -> P<StmtKind> {
        let mut decls = Vec::new();
        loop {
            match self.tok().clone() {
                Tok::Str(_) => {
                    self.pos += 1;
                    if self.eat_kw("with") && self.is("{") {
                        self.pos = self.toks.get(self.pos).map_or(self.pos, |t| t.close) + 1;
                    }
                    break;
                }
                Tok::Ident(n) if &*n == "from" && matches!(self.peek_at(1), Tok::Str(_)) => self.pos += 1,
                Tok::Ident(n) => {
                    self.pos += 1;
                    if !self.kw("as") {
                        let s = self.names.intern(&n);
                        decls.push((Pat::Ident(s), None));
                    } else {
                        self.pos += 1;
                    }
                }
                Tok::P("*") => {
                    self.pos += 1;
                    if !self.eat_kw("as") {
                        return self.unexpected();
                    }
                }
                Tok::P("{" | "}" | ",") => self.pos += 1,
                _ => return self.unexpected(),
            }
        }
        self.semi()?;
        Ok(StmtKind::Decl(DeclKind::Let, decls))
    }

    fn boxed_stmt(&mut self) -> P<Box<Stmt>> {
        Ok(Box::new(self.sub_stmt()?))
    }
    /// Statement position that may also hold a (sloppy-mode) declaration.
    fn sub_stmt(&mut self) -> P<Stmt> {
        if self.kw("function") {
            let line = self.line();
            let mut b = Block::default();
            self.item(&mut b)?;
            return Ok(Stmt { kind: StmtKind::Block(b), line });
        }
        self.stmt()
    }
    fn paren_expr(&mut self) -> P<Expr> {
        self.expect("(")?;
        let e = self.expr()?;
        self.expect(")")?;
        Ok(e)
    }
    fn label(&mut self) -> P<Option<Sym>> {
        let l = if !self.nl() && matches!(self.tok(), Tok::Ident(_)) { Some(self.binding()?) } else { None };
        self.semi()?;
        Ok(l)
    }

    fn stmt(&mut self) -> P<Stmt> {
        self.guard()?;
        let line = self.line();
        let kind = self.stmt_kind()?;
        Ok(Stmt { kind, line })
    }

    fn stmt_kind(&mut self) -> P<StmtKind> {
        if self.is("{") {
            return Ok(StmtKind::Block(self.block()?));
        }
        if self.eat(";") {
            return Ok(StmtKind::Empty);
        }
        let Tok::Ident(word) = self.tok() else { return self.expr_stmt() };
        let word = word.clone();
        if self.is_at(1, ":") && !reserved(&word) {
            let l = self.binding()?;
            self.pos += 1;
            return Ok(StmtKind::Labeled(l, self.boxed_stmt()?));
        }
        let decl = match &*word {
            "var" => Some(DeclKind::Var),
            "const" => Some(DeclKind::Const),
            "let" if matches!(self.peek_at(1), Tok::Ident(_) | Tok::P("[" | "{")) => Some(DeclKind::Let),
            _ => None,
        };
        if let Some(k) = decl {
            self.pos += 1;
            let d = self.declarators(k)?;
            self.semi()?;
            return Ok(StmtKind::Decl(k, d));
        }
        match &*word {
            "import" if self.is_at(1, "(") || self.is_at(1, ".") => return self.expr_stmt(),
            "if" | "for" | "while" | "do" | "return" | "break" | "continue" | "throw" | "try" | "switch" | "class"
            | "debugger" | "import" => self.pos += 1,
            _ => return self.expr_stmt(),
        }
        Ok(match &*word {
            "if" => {
                let c = self.paren_expr()?;
                let a = self.boxed_stmt()?;
                let b = if self.eat_kw("else") { Some(self.boxed_stmt()?) } else { None };
                StmtKind::If(c, a, b)
            }
            "for" => return self.for_stmt(),
            "while" => StmtKind::While(self.paren_expr()?, self.boxed_stmt()?),
            "do" => {
                let b = self.boxed_stmt()?;
                if !self.eat_kw("while") {
                    return self.unexpected();
                }
                let c = self.paren_expr()?;
                self.eat(";");
                StmtKind::DoWhile(b, c)
            }
            "return" => {
                let none = self.nl() || self.is(";") || self.is("}") || matches!(self.tok(), Tok::Eof);
                let e = if none { None } else { Some(self.expr()?) };
                self.semi()?;
                StmtKind::Return(e)
            }
            "break" => StmtKind::Break(self.label()?),
            "continue" => StmtKind::Continue(self.label()?),
            "throw" => {
                let e = self.expr()?;
                self.semi()?;
                StmtKind::Throw(e)
            }
            "try" => {
                let block = self.block()?;
                let (mut param, mut handler) = (None, None);
                if self.eat_kw("catch") {
                    if self.eat("(") {
                        param = Some(self.pattern()?);
                        self.expect(")")?;
                    }
                    handler = Some(self.block()?);
                }
                let finalizer = if self.eat_kw("finally") { Some(self.block()?) } else { None };
                if handler.is_none() && finalizer.is_none() {
                    return self.err("Missing catch or finally after try");
                }
                StmtKind::Try(Box::new(Try { block, param, handler, finalizer }))
            }
            "switch" => {
                let disc = self.paren_expr()?;
                self.expect("{")?;
                let mut cases = Vec::new();
                let mut body = Block::default();
                while !self.eat("}") {
                    if self.eat_kw("default") {
                        cases.push((None, body.stmts.len()));
                        self.expect(":")?;
                    } else if self.eat_kw("case") {
                        cases.push((Some(self.expr()?), body.stmts.len()));
                        self.expect(":")?;
                    } else if cases.is_empty() || matches!(self.tok(), Tok::Eof) {
                        return self.unexpected();
                    } else {
                        self.item(&mut body)?;
                    }
                }
                StmtKind::Switch(Box::new(Switch { disc, cases, body }))
            }
            "class" => StmtKind::Class(Rc::new(self.class()?)),
            "import" => return self.import(),
            _ => {
                self.semi()?;
                StmtKind::Empty
            }
        })
    }

    fn expr_stmt(&mut self) -> P<StmtKind> {
        let e = self.expr()?;
        self.semi()?;
        Ok(StmtKind::Expr(e))
    }

    fn declare_vars(&mut self, p: &Pat) {
        match p {
            Pat::Ident(s) => {
                let s = *s;
                self.ctx(|c| {
                    if !c.vars.contains(&s) {
                        c.vars.push(s);
                    }
                });
            }
            Pat::Expr(_) => {}
            Pat::Array(items, rest) => {
                items.iter().flatten().for_each(|i| self.declare_vars(&i.pat));
                rest.iter().for_each(|r| self.declare_vars(r));
            }
            Pat::Object(items, rest) => {
                items.iter().for_each(|(_, i)| self.declare_vars(&i.pat));
                rest.iter().for_each(|r| self.declare_vars(r));
            }
        }
    }

    fn declarators(&mut self, kind: DeclKind) -> P<Vec<(Pat, Option<Expr>)>> {
        let mut out = Vec::new();
        loop {
            let pat = self.pattern()?;
            if kind == DeclKind::Var {
                self.declare_vars(&pat);
            }
            let mut init = if self.eat("=") { Some(self.assign()?) } else { None };
            if let (Pat::Ident(s), Some(e)) = (&pat, &mut init) {
                name_value(e, &self.names.name(*s));
            }
            out.push((pat, init));
            if !self.eat(",") {
                return Ok(out);
            }
        }
    }

    fn for_stmt(&mut self) -> P<StmtKind> {
        let awaits = self.eat_kw("await");
        self.expect("(")?;
        let closures = self.closures;
        let decl = match self.tok() {
            Tok::Ident(n) => match &**n {
                "var" => Some(DeclKind::Var),
                "const" => Some(DeclKind::Const),
                "let" => Some(DeclKind::Let),
                _ => None,
            },
            _ => None,
        };
        self.no_in = true;
        let init = if let Some(k) = decl {
            self.pos += 1;
            self.declarators(k).map(|d| ForInit::Decl(k, d))
        } else if self.is(";") {
            Ok(ForInit::None)
        } else {
            self.expr().map(ForInit::Expr)
        };
        self.no_in = false;
        let init = init?;
        let of = self.kw("of");
        if of || self.kw("in") {
            self.pos += 1;
            let pat = match init {
                ForInit::Decl(_, mut d) if d.len() == 1 => match d.pop() {
                    Some((p, _)) => p,
                    None => return self.unexpected(),
                },
                ForInit::Expr(e) => self.to_pat(e)?,
                _ => return self.unexpected(),
            };
            let iter = if of { self.assign()? } else { self.expr()? };
            self.expect(")")?;
            let body = self.sub_stmt()?;
            return Ok(StmtKind::ForEach(Box::new(ForEach { decl, pat, iter, body, of, awaits })));
        }
        self.expect(";")?;
        let test = if self.is(";") { None } else { Some(self.expr()?) };
        self.expect(";")?;
        let update = if self.is(")") { None } else { Some(self.expr()?) };
        self.expect(")")?;
        let body = self.sub_stmt()?;
        let per_iter = self.closures != closures;
        Ok(StmtKind::For(Box::new(ForLoop { init, test, update, body, per_iter })))
    }

    // Patterns

    fn pattern(&mut self) -> P<Pat> {
        self.guard()?;
        if self.eat("[") {
            let mut items = Vec::new();
            let mut rest = None;
            while !self.eat("]") {
                if self.eat(",") {
                    items.push(None);
                    continue;
                }
                if self.eat("...") {
                    rest = Some(Box::new(self.pattern()?));
                } else {
                    items.push(Some(self.pat_default()?));
                }
                if !self.is("]") {
                    self.expect(",")?;
                }
            }
            return Ok(Pat::Array(items, rest));
        }
        if self.eat("{") {
            let mut items = Vec::new();
            let mut rest = None;
            while !self.eat("}") {
                if self.eat("...") {
                    rest = Some(Box::new(self.pattern()?));
                } else {
                    let shorthand = match self.tok() {
                        Tok::Ident(n) if !self.is_at(1, ":") => Some(n.clone()),
                        _ => None,
                    };
                    if let Some(n) = shorthand {
                        let pd = self.pat_default()?;
                        items.push((PropKey::Static(n), pd));
                    } else {
                        let key = self.prop_key()?;
                        self.expect(":")?;
                        items.push((key, self.pat_default()?));
                    }
                }
                if !self.is("}") {
                    self.expect(",")?;
                }
            }
            return Ok(Pat::Object(items, rest));
        }
        Ok(Pat::Ident(self.binding()?))
    }
    fn pat_default(&mut self) -> P<PatDefault> {
        let pat = self.pattern()?;
        let default = if self.eat("=") { Some(self.nested_assign()?) } else { None };
        Ok(PatDefault { pat, default })
    }

    fn to_pat(&self, e: Expr) -> P<Pat> {
        Ok(match e {
            Expr::Ident(s, _) => Pat::Ident(s),
            Expr::Member { .. } | Expr::Index { .. } | Expr::SuperMember(_) => Pat::Expr(e),
            Expr::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                let mut rest = None;
                for i in items {
                    match i {
                        Item::Hole => out.push(None),
                        Item::One(e) => out.push(Some(self.to_pat_default(e)?)),
                        Item::Spread(e) => rest = Some(Box::new(self.to_pat(e)?)),
                    }
                }
                Pat::Array(out, rest)
            }
            Expr::Object(props) => {
                let mut out = Vec::with_capacity(props.len());
                let mut rest = None;
                for p in props {
                    match p {
                        Prop::Value(k, e) => out.push((k, self.to_pat_default(e)?)),
                        Prop::Spread(e) => rest = Some(Box::new(self.to_pat(e)?)),
                        _ => return self.err("Invalid destructuring assignment target"),
                    }
                }
                Pat::Object(out, rest)
            }
            _ => return self.err("Invalid left-hand side in assignment"),
        })
    }
    fn to_pat_default(&self, e: Expr) -> P<PatDefault> {
        Ok(match e {
            Expr::Assign(pat, d) => PatDefault { pat: *pat, default: Some(*d) },
            e => PatDefault { pat: self.to_pat(e)?, default: None },
        })
    }

    // Functions and classes

    /// At `function`; consumes the whole function.
    fn function(&mut self, is_async: bool, decl: bool) -> P<Func> {
        self.pos += 1;
        let is_gen = self.eat("*");
        let name = if self.is("(") { Rc::from("") } else { self.binding_name()? };
        if decl && name.is_empty() {
            return self.unexpected();
        }
        let mut f = self.func_rest(name, FnFlags { arrow: false, is_async, is_gen })?;
        if !decl && !f.name.is_empty() {
            f.self_sym = Some(self.names.intern(&f.name));
        }
        Ok(f)
    }

    /// Parameters and body.
    fn func_rest(&mut self, name: Rc<str>, flags: FnFlags) -> P<Func> {
        self.closures += 1;
        self.fns.push(FnCtx::default());
        let no_in = std::mem::take(&mut self.no_in);
        let r = self.func_inner(name, flags, no_in);
        self.no_in = no_in;
        let ctx = self.fns.pop().unwrap_or_default();
        let mut f = r?;
        if flags.arrow {
            self.ctx(|c| {
                c.uses_this |= ctx.uses_this;
                c.uses_args |= ctx.uses_args;
                c.uses_super |= ctx.uses_super;
            });
        }
        (f.vars, f.uses_this, f.uses_args, f.uses_super) = (ctx.vars, ctx.uses_this, ctx.uses_args, ctx.uses_super);
        Ok(f)
    }
    fn func_inner(&mut self, name: Rc<str>, flags: FnFlags, no_in: bool) -> P<Func> {
        let mut params = Vec::new();
        let mut rest = None;
        if flags.arrow && !self.is("(") {
            params.push(PatDefault { pat: Pat::Ident(self.binding()?), default: None });
        } else {
            self.expect("(")?;
            while !self.eat(")") {
                if self.eat("...") {
                    rest = Some(self.pattern()?);
                } else {
                    params.push(self.pat_default()?);
                }
                if !self.is(")") {
                    self.expect(",")?;
                }
            }
        }
        if flags.arrow {
            self.expect("=>")?;
        }
        let body = if flags.arrow && !self.is("{") {
            self.no_in = no_in;
            Body::Expr(self.assign()?)
        } else {
            Body::Block(self.block()?)
        };
        Ok(Func {
            name,
            self_sym: None,
            params,
            rest,
            body,
            vars: Vec::new(),
            arrow: flags.arrow,
            is_async: flags.is_async,
            is_gen: flags.is_gen,
            uses_this: false,
            uses_args: false,
            uses_super: false,
        })
    }
    /// Zero-argument method wrapping a field initializer or static block.
    fn thunk(&mut self, name: Rc<str>, block: bool) -> P<Rc<Func>> {
        self.closures += 1;
        self.fns.push(FnCtx::default());
        let body = if block { self.block().map(Body::Block) } else { self.assign().map(Body::Expr) };
        let c = self.fns.pop().unwrap_or_default();
        Ok(Rc::new(Func {
            name,
            self_sym: None,
            params: Vec::new(),
            rest: None,
            body: body?,
            vars: c.vars,
            arrow: false,
            is_async: false,
            is_gen: false,
            uses_this: c.uses_this,
            uses_args: c.uses_args,
            uses_super: c.uses_super,
        }))
    }

    fn prop_key(&mut self) -> P<PropKey> {
        if self.eat("[") {
            let e = self.nested_assign()?;
            self.expect("]")?;
            return Ok(PropKey::Computed(Box::new(e)));
        }
        let k = match self.tok() {
            Tok::Ident(n) | Tok::Str(n) | Tok::Private(n) => n.clone(),
            Tok::Num(n) => Rc::from(super::value::num_to_string(*n)),
            _ => return self.unexpected(),
        };
        self.pos += 1;
        Ok(PropKey::Static(k))
    }

    /// Consumes a `get`/`set`/`async`/`static` modifier only when a key follows it.
    fn modifier(&mut self, w: &str) -> bool {
        let hit = self.kw(w)
            && (matches!(self.peek_at(1), Tok::Ident(_) | Tok::Str(_) | Tok::Num(_) | Tok::Private(_) | Tok::P("["))
                || (w != "get" && w != "set" && self.is_at(1, "*"))
                || (w == "static" && self.is_at(1, "{")));
        self.pos += usize::from(hit);
        hit
    }

    /// At `class` + 1.
    fn class(&mut self) -> P<Class> {
        self.closures += 1;
        let (mut name, mut display) = (None, Rc::from(""));
        if !self.is("{") && !self.kw("extends") {
            display = self.binding_name()?;
            name = Some(self.names.intern(&display));
        }
        let parent = if self.eat_kw("extends") { Some(self.postfix()?) } else { None };
        self.expect("{")?;
        let mut ctor = None;
        let mut members = Vec::new();
        while !self.eat("}") {
            if self.eat(";") {
                continue;
            }
            let is_static = self.modifier("static");
            if is_static && self.is("{") {
                let f = self.thunk(Rc::from(""), true)?;
                let key = PropKey::Static(Rc::from(""));
                members.push(ClassMember { key, is_static, kind: MemberKind::StaticBlock(f) });
                continue;
            }
            let is_async = self.modifier("async");
            let is_gen = self.eat("*");
            let get = self.modifier("get");
            let set = !get && self.modifier("set");
            let key = self.prop_key()?;
            let fname = match &key {
                PropKey::Static(s) => s.clone(),
                PropKey::Computed(_) => Rc::from(""),
            };
            let kind = if self.is("(") {
                let f = Rc::new(self.func_rest(fname.clone(), FnFlags { arrow: false, is_async, is_gen })?);
                if get {
                    MemberKind::Get(f)
                } else if set {
                    MemberKind::Set(f)
                } else if !is_static && &*fname == "constructor" {
                    ctor = Some(f);
                    continue;
                } else {
                    MemberKind::Method(f)
                }
            } else {
                let init = if self.eat("=") { Some(self.thunk(fname, false)?) } else { None };
                self.semi()?;
                MemberKind::Field(init)
            };
            members.push(ClassMember { key, is_static, kind });
        }
        Ok(Class { name, display, parent, ctor, members })
    }

    // Expressions

    fn expr(&mut self) -> P<Expr> {
        let first = self.assign()?;
        if !self.is(",") {
            return Ok(first);
        }
        let mut list = vec![first];
        while self.eat(",") {
            list.push(self.assign()?);
        }
        Ok(Expr::Seq(list))
    }
    /// Assignment expression inside brackets, where `in` is always allowed.
    fn nested_assign(&mut self) -> P<Expr> {
        let no_in = std::mem::take(&mut self.no_in);
        let r = self.assign();
        self.no_in = no_in;
        r
    }

    fn arrow_ahead(&self) -> bool {
        match self.tok() {
            Tok::P("(") => {
                let close = self.toks.get(self.pos).map_or(0, |t| t.close);
                matches!(self.toks.get(close + 1), Some(Token { tok: Tok::P("=>"), .. }))
            }
            Tok::Ident(n) => self.is_at(1, "=>") && !reserved(n),
            _ => false,
        }
    }

    fn assign(&mut self) -> P<Expr> {
        self.guard()?;
        if self.kw("async") && !self.is_at(1, "=>") {
            self.pos += 1;
            if !self.nl() && self.arrow_ahead() {
                let flags = FnFlags { arrow: true, is_async: true, is_gen: false };
                return Ok(Expr::Func(Rc::new(self.func_rest(Rc::from(""), flags)?)));
            }
            self.pos -= 1;
        }
        if self.arrow_ahead() {
            let flags = FnFlags { arrow: true, ..FnFlags::default() };
            return Ok(Expr::Func(Rc::new(self.func_rest(Rc::from(""), flags)?)));
        }
        if self.eat_kw("yield") {
            let star = self.eat("*");
            let none = !star
                && (self.nl()
                    || matches!(self.tok(), Tok::Eof | Tok::P(")" | "]" | "}" | "," | ";" | ":")));
            let arg = if none { None } else { Some(Box::new(self.assign()?)) };
            return Ok(Expr::Yield(arg, star));
        }
        let left = self.conditional()?;
        let Tok::P(p) = self.tok() else { return Ok(left) };
        let p = *p;
        if p == "=" {
            self.pos += 1;
            let pat = self.to_pat(left)?;
            let mut v = self.assign()?;
            if let Pat::Ident(s) = &pat {
                name_value(&mut v, &self.names.name(*s));
            }
            return Ok(Expr::Assign(Box::new(pat), Box::new(v)));
        }
        let Some(op) = assign_op(p) else { return Ok(left) };
        self.simple_target(&left)?;
        self.pos += 1;
        let (l, r) = (Box::new(left), Box::new(self.assign()?));
        Ok(match op {
            Ok(op) => Expr::AssignOp(op, l, r),
            Err(op) => Expr::AssignLogic(op, l, r),
        })
    }
    fn simple_target(&self, e: &Expr) -> P<()> {
        match e {
            Expr::Ident(..) | Expr::Member { .. } | Expr::Index { .. } | Expr::SuperMember(_) => Ok(()),
            _ => self.err("Invalid left-hand side in assignment"),
        }
    }

    fn conditional(&mut self) -> P<Expr> {
        let c = self.binary(0)?;
        if !self.eat("?") {
            return Ok(c);
        }
        let a = self.nested_assign()?;
        self.expect(":")?;
        let b = self.assign()?;
        Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)))
    }

    fn binary(&mut self, min: u8) -> P<Expr> {
        let mut left = if let Tok::Private(n) = self.tok() {
            let n = n.clone();
            self.pos += 1;
            Expr::Str(n)
        } else {
            self.unary()?
        };
        let mut chain = 0;
        while let Some((prec, op)) = binary_op(self.tok(), self.no_in) {
            if prec <= min {
                break;
            }
            chain += 1;
            if chain > MAX_CHAIN {
                return self.err("Expression too long");
            }
            self.pos += 1;
            let right = Box::new(self.binary(if prec == 12 { prec - 1 } else { prec })?);
            left = match op {
                Ok(op) => Expr::Binary(op, Box::new(left), right),
                Err(op) => Expr::Logic(op, Box::new(left), right),
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> P<Expr> {
        self.guard()?;
        let op = match self.tok() {
            Tok::P(p) => match *p {
                "-" => Some(UnOp::Neg),
                "+" => Some(UnOp::Plus),
                "!" => Some(UnOp::Not),
                "~" => Some(UnOp::BitNot),
                "++" | "--" => {
                    let delta = if *p == "++" { 1.0 } else { -1.0 };
                    self.pos += 1;
                    let target = Box::new(self.unary()?);
                    self.simple_target(&target)?;
                    return Ok(Expr::Update { target, delta, prefix: true });
                }
                _ => None,
            },
            Tok::Ident(n) => match &**n {
                "void" => Some(UnOp::Void),
                "typeof" => {
                    self.pos += 1;
                    return Ok(Expr::Typeof(Box::new(self.unary()?)));
                }
                "delete" => {
                    self.pos += 1;
                    return Ok(Expr::Delete(Box::new(self.unary()?)));
                }
                "await" => {
                    self.pos += 1;
                    return Ok(Expr::Await(Box::new(self.unary()?)));
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(op) = op {
            self.pos += 1;
            return Ok(match (op, self.unary()?) {
                (UnOp::Neg, Expr::Num(n)) => Expr::Num(-n),
                (op, e) => Expr::Unary(op, Box::new(e)),
            });
        }
        let e = self.postfix()?;
        if (self.is("++") || self.is("--")) && !self.nl() {
            self.simple_target(&e)?;
            let delta = if self.is("++") { 1.0 } else { -1.0 };
            self.pos += 1;
            return Ok(Expr::Update { target: Box::new(e), delta, prefix: false });
        }
        Ok(e)
    }

    fn items(&mut self, close: &str) -> P<Vec<Item>> {
        let no_in = std::mem::take(&mut self.no_in);
        let mut out = Vec::new();
        while !self.eat(close) {
            if close == "]" && self.eat(",") {
                out.push(Item::Hole);
                continue;
            }
            out.push(if self.eat("...") { Item::Spread(self.assign()?) } else { Item::One(self.assign()?) });
            if !self.is(close) {
                self.expect(",")?;
            }
        }
        self.no_in = no_in;
        Ok(out)
    }

    fn postfix(&mut self) -> P<Expr> {
        let mut e = self.primary()?;
        let mut chained = false;
        let mut links = 0;
        loop {
            links += 1;
            if links > MAX_CHAIN {
                return self.err("Expression too long");
            }
            let line = self.line();
            let opt = self.eat("?.");
            chained |= opt;
            if self.is("(") {
                self.pos += 1;
                let args = self.items(")")?;
                e = Expr::Call { callee: Box::new(e), args, opt, line };
            } else if self.is("[") {
                e = self.index(e, opt, line)?;
            } else if let Tok::Template(t) = self.tok() {
                let t = t.clone();
                self.pos += 1;
                e = Expr::Tagged(Box::new(e), Box::new(self.template(&t)?));
            } else if opt || self.eat(".") {
                e = Expr::Member { obj: Box::new(e), key: self.member_name()?, opt, line };
            } else {
                break;
            }
        }
        Ok(if chained { Expr::Chain(Box::new(e)) } else { e })
    }
    fn index(&mut self, obj: Expr, opt: bool, line: u32) -> P<Expr> {
        self.pos += 1;
        let no_in = std::mem::take(&mut self.no_in);
        let key = self.expr()?;
        self.no_in = no_in;
        self.expect("]")?;
        Ok(match key {
            Expr::Str(key) => Expr::Member { obj: Box::new(obj), key, opt, line },
            key => Expr::Index { obj: Box::new(obj), key: Box::new(key), opt, line },
        })
    }
    fn member_name(&mut self) -> P<Rc<str>> {
        let (Tok::Ident(n) | Tok::Private(n)) = self.tok() else { return self.unexpected() };
        let n = n.clone();
        self.pos += 1;
        Ok(n)
    }

    fn template(&mut self, t: &super::lexer::TemplateTok) -> P<Template> {
        let mut exprs = Vec::with_capacity(t.exprs.len());
        for toks in &t.exprs {
            let saved = (std::mem::replace(&mut self.toks, toks.clone()), std::mem::take(&mut self.pos));
            let no_in = std::mem::take(&mut self.no_in);
            let e = self.expr()?;
            if !matches!(self.tok(), Tok::Eof) {
                return self.unexpected();
            }
            exprs.push(e);
            (self.toks, self.pos) = saved;
            self.no_in = no_in;
        }
        Ok(Template { cooked: t.cooked.clone(), raw: t.raw.clone(), exprs })
    }

    fn new_expr(&mut self) -> P<Expr> {
        let line = self.line();
        if self.eat(".") {
            self.pos += 1;
            return Ok(Expr::Ident(SYM_NEW_TARGET, line));
        }
        let mut callee = if self.eat_kw("new") { self.new_expr()? } else { self.primary()? };
        loop {
            let line = self.line();
            if self.is("[") {
                callee = self.index(callee, false, line)?;
            } else if self.eat(".") {
                callee = Expr::Member { obj: Box::new(callee), key: self.member_name()?, opt: false, line };
            } else {
                break;
            }
        }
        let args = if self.eat("(") { self.items(")")? } else { Vec::new() };
        Ok(Expr::New { callee: Box::new(callee), args, line })
    }

    fn primary(&mut self) -> P<Expr> {
        self.guard()?;
        let line = self.line();
        let tok = self.tok().clone();
        self.pos += 1;
        Ok(match tok {
            Tok::Num(n) => Expr::Num(n),
            Tok::Str(s) => Expr::Str(s),
            Tok::Regex(p, f) => Expr::Regex(p, f),
            Tok::Template(t) => Expr::Template(Box::new(self.template(&t)?)),
            Tok::P("(") => {
                let no_in = std::mem::take(&mut self.no_in);
                let e = self.expr()?;
                self.no_in = no_in;
                self.expect(")")?;
                e
            }
            Tok::P("[") => Expr::Array(self.items("]")?),
            Tok::P("{") => self.object()?,
            Tok::Ident(n) => match &*n {
                "function" => {
                    self.pos -= 1;
                    Expr::Func(Rc::new(self.function(false, false)?))
                }
                "async" if self.kw("function") && !self.nl() => Expr::Func(Rc::new(self.function(true, false)?)),
                "class" => Expr::Class(Rc::new(self.class()?)),
                "this" => {
                    self.ctx(|c| c.uses_this = true);
                    Expr::Ident(SYM_THIS, line)
                }
                "null" => Expr::Null,
                "undefined" => Expr::Undefined,
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                "new" => self.new_expr()?,
                "super" => {
                    self.ctx(|c| (c.uses_super, c.uses_this) = (true, true));
                    if self.eat("(") {
                        Expr::SuperCall(self.items(")")?, line)
                    } else if self.eat("[") {
                        let k = self.expr()?;
                        self.expect("]")?;
                        Expr::SuperMember(Box::new(k))
                    } else {
                        self.expect(".")?;
                        Expr::SuperMember(Box::new(Expr::Str(self.member_name()?)))
                    }
                }
                "import" => {
                    // `import.meta` is an empty object; dynamic `import()` yields undefined.
                    if self.eat(".") {
                        self.pos += 1;
                        Expr::Object(Vec::new())
                    } else {
                        self.expect("(")?;
                        self.items(")")?;
                        Expr::Undefined
                    }
                }
                w if reserved(w) => {
                    self.pos -= 1;
                    return self.unexpected();
                }
                w => {
                    if w == "arguments" {
                        self.ctx(|c| c.uses_args = true);
                    }
                    Expr::Ident(self.names.intern(&n), line)
                }
            },
            _ => {
                self.pos -= 1;
                return self.unexpected();
            }
        })
    }

    /// After `{`.
    fn object(&mut self) -> P<Expr> {
        let no_in = std::mem::take(&mut self.no_in);
        let mut props = Vec::new();
        while !self.eat("}") {
            if self.eat("...") {
                props.push(Prop::Spread(self.assign()?));
            } else {
                props.push(self.object_prop()?);
            }
            if !self.is("}") {
                self.expect(",")?;
            }
        }
        self.no_in = no_in;
        Ok(Expr::Object(props))
    }
    fn object_prop(&mut self) -> P<Prop> {
        let is_async = self.modifier("async");
        let is_gen = self.eat("*");
        let get = self.modifier("get");
        let set = !get && self.modifier("set");
        let line = self.line();
        let ident = matches!(self.tok(), Tok::Ident(_));
        let key = self.prop_key()?;
        let name = match &key {
            PropKey::Static(s) => s.clone(),
            PropKey::Computed(_) => Rc::from(""),
        };
        if self.is("(") {
            let f = Rc::new(self.func_rest(name, FnFlags { arrow: false, is_async, is_gen })?);
            return Ok(if get {
                Prop::Get(key, f)
            } else if set {
                Prop::Set(key, f)
            } else {
                Prop::Value(key, Expr::Func(f))
            });
        }
        if self.eat(":") {
            let mut v = self.assign()?;
            name_value(&mut v, &name);
            return Ok(Prop::Value(key, v));
        }
        if !ident || (reserved(&name) && &*name != "this") {
            return self.unexpected();
        }
        if &*name == "undefined" {
            return Ok(Prop::Value(key, Expr::Undefined));
        }
        if &*name == "arguments" {
            self.ctx(|c| c.uses_args = true);
        }
        let sym = self.names.intern(&name);
        let v = if self.eat("=") {
            Expr::Assign(Box::new(Pat::Ident(sym)), Box::new(self.assign()?))
        } else {
            Expr::Ident(sym, line)
        };
        Ok(Prop::Value(key, v))
    }
}
