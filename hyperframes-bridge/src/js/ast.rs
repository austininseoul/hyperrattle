//! Syntax tree.
use std::rc::Rc;

/// Interned identifier.
pub type Sym = u32;
pub const SYM_THIS: Sym = 0;
pub const SYM_ARGUMENTS: Sym = 1;
/// Object whose prototype `super` resolves against.
pub const SYM_HOME: Sym = 2;
pub const SYM_NEW_TARGET: Sym = 3;
pub const WELL_KNOWN: [&str; 4] = ["this", "arguments", "@@home", "new.target"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    In,
    InstanceOf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicOp {
    And,
    Or,
    Nullish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
    BitNot,
    Void,
}

#[derive(Debug)]
pub enum PropKey {
    Static(Rc<str>),
    Computed(Box<Expr>),
}

#[derive(Debug)]
pub enum Prop {
    Value(PropKey, Expr),
    Get(PropKey, Rc<Func>),
    Set(PropKey, Rc<Func>),
    Spread(Expr),
}

/// Call argument or array element.
#[derive(Debug)]
pub enum Item {
    One(Expr),
    Spread(Expr),
    Hole,
}

#[derive(Debug)]
pub struct Template {
    pub cooked: Vec<Rc<str>>,
    pub raw: Vec<Rc<str>>,
    pub exprs: Vec<Expr>,
}

#[derive(Debug)]
pub enum Expr {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Regex(Rc<str>, Rc<str>),
    Template(Box<Template>),
    Tagged(Box<Expr>, Box<Template>),
    Ident(Sym, u32),
    Array(Vec<Item>),
    Object(Vec<Prop>),
    Func(Rc<Func>),
    Class(Rc<Class>),
    Unary(UnOp, Box<Expr>),
    Typeof(Box<Expr>),
    Delete(Box<Expr>),
    Update { target: Box<Expr>, delta: f64, prefix: bool },
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Logic(LogicOp, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Assign(Box<Pat>, Box<Expr>),
    AssignOp(BinOp, Box<Expr>, Box<Expr>),
    AssignLogic(LogicOp, Box<Expr>, Box<Expr>),
    Seq(Vec<Expr>),
    Member { obj: Box<Expr>, key: Rc<str>, opt: bool, line: u32 },
    Index { obj: Box<Expr>, key: Box<Expr>, opt: bool, line: u32 },
    Call { callee: Box<Expr>, args: Vec<Item>, opt: bool, line: u32 },
    New { callee: Box<Expr>, args: Vec<Item>, line: u32 },
    /// Boundary at which `?.` short-circuiting stops.
    Chain(Box<Expr>),
    SuperCall(Vec<Item>, u32),
    SuperMember(Box<Expr>),
    Yield(Option<Box<Expr>>, bool),
    Await(Box<Expr>),
}

#[derive(Debug)]
pub struct PatDefault {
    pub pat: Pat,
    pub default: Option<Expr>,
}

#[derive(Debug)]
pub enum Pat {
    Ident(Sym),
    /// Member expression (assignment targets only).
    Expr(Expr),
    Array(Vec<Option<PatDefault>>, Option<Box<Pat>>),
    Object(Vec<(PropKey, PatDefault)>, Option<Box<Pat>>),
}

#[derive(Debug)]
pub enum Body {
    Block(Block),
    Expr(Expr),
}

#[derive(Debug)]
pub struct Func {
    pub name: Rc<str>,
    /// Binding visible inside a named function expression.
    pub self_sym: Option<Sym>,
    pub params: Vec<PatDefault>,
    pub rest: Option<Pat>,
    pub body: Body,
    pub vars: Vec<Sym>,
    pub arrow: bool,
    pub is_async: bool,
    pub is_gen: bool,
    pub uses_this: bool,
    pub uses_args: bool,
    pub uses_super: bool,
}

#[derive(Debug)]
pub enum MemberKind {
    Method(Rc<Func>),
    Get(Rc<Func>),
    Set(Rc<Func>),
    Field(Option<Rc<Func>>),
    StaticBlock(Rc<Func>),
}

#[derive(Debug)]
pub struct ClassMember {
    pub key: PropKey,
    pub is_static: bool,
    pub kind: MemberKind,
}

#[derive(Debug)]
pub struct Class {
    pub name: Option<Sym>,
    pub display: Rc<str>,
    pub parent: Option<Expr>,
    pub ctor: Option<Rc<Func>>,
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Default)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// Hoisted function declarations.
    pub funcs: Vec<(Sym, Rc<Func>)>,
    /// Contains lexical declarations and therefore needs its own scope.
    pub scoped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclKind {
    Var,
    Let,
    Const,
}

#[derive(Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: u32,
}

#[derive(Debug)]
pub enum ForInit {
    None,
    Decl(DeclKind, Vec<(Pat, Option<Expr>)>),
    Expr(Expr),
}

#[derive(Debug)]
pub struct ForLoop {
    pub init: ForInit,
    pub test: Option<Expr>,
    pub update: Option<Expr>,
    pub body: Stmt,
    /// The loop contains closures, so `let` bindings must be copied per iteration.
    pub per_iter: bool,
}

#[derive(Debug)]
pub struct ForEach {
    pub decl: Option<DeclKind>,
    pub pat: Pat,
    pub iter: Expr,
    pub body: Stmt,
    pub of: bool,
    pub awaits: bool,
}

#[derive(Debug)]
pub struct Try {
    pub block: Block,
    pub param: Option<Pat>,
    pub handler: Option<Block>,
    pub finalizer: Option<Block>,
}

#[derive(Debug)]
pub struct Switch {
    pub disc: Expr,
    /// `(test, first statement index)`; `None` is `default`.
    pub cases: Vec<(Option<Expr>, usize)>,
    pub body: Block,
}

#[derive(Debug)]
pub enum StmtKind {
    Empty,
    Expr(Expr),
    Decl(DeclKind, Vec<(Pat, Option<Expr>)>),
    Class(Rc<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Box<ForLoop>),
    ForEach(Box<ForEach>),
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Block(Block),
    Break(Option<Sym>),
    Continue(Option<Sym>),
    Throw(Expr),
    Try(Box<Try>),
    Switch(Box<Switch>),
    Labeled(Sym, Box<Stmt>),
}
