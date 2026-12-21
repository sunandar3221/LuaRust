use crate::lexer::Token;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub stmts: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub tokens: Vec<Token>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// Shebang line at the start of a file (`#!/...`).
    Shebang(String),
    /// Full-line comment. Emitted back as a Rust comment.
    Comment(String),
    /// Attribute line such as `#[derive(Debug)]`.
    Attribute(Vec<Token>),
    Use {
        vis: String,
        tree: Vec<Token>,
    },
    /// `const`, `static`, or `type` declaration: `{prefix} {tokens};`.
    RawDecl {
        prefix: String,
        tokens: Vec<Token>,
    },
    Struct {
        vis: String,
        header: Vec<Token>,
        kind: StructKind,
    },
    Enum {
        vis: String,
        header: Vec<Token>,
        members: Vec<Member>,
    },
    Impl {
        defaultness: bool,
        unsafety: bool,
        header: Vec<Token>,
        body: Vec<Stmt>,
    },
    Trait {
        vis: String,
        unsafety: bool,
        auto: bool,
        header: Vec<Token>,
        /// `None` for a trait alias (`trait A = B;`).
        body: Option<Vec<Stmt>>,
    },
    Union {
        vis: String,
        header: Vec<Token>,
        members: Vec<Member>,
    },
    ForeignMod {
        unsafety: bool,
        abi: Option<String>,
        body: Vec<Stmt>,
    },
    MacroRules {
        name: Token,
        open: char,
        close: char,
        body: Vec<Token>,
    },
    Mod {
        vis: String,
        unsafety: bool,
        header: Vec<Token>,
        /// `None` means `mod name;`; `Some` is an inline module.
        body: Option<Vec<Stmt>>,
    },
    Function {
        vis: String,
        defaultness: bool,
        constness: bool,
        asyncness: bool,
        unsafety: bool,
        abi: Option<String>,
        /// Function name plus optional generics, e.g. `fib<T: Copy>`.
        header: Vec<Token>,
        params: Vec<Token>,
        /// Return type and/or `where` clause that followed the parameter list.
        suffix: Vec<Token>,
        /// `None` is a body-less signature (valid in traits and extern blocks).
        body: Option<Vec<Stmt>>,
    },
    Local {
        /// Pattern, optional `mut`, and optional type annotation.
        left: Vec<Token>,
        init: Option<Expr>,
        /// Optional diverging `else ... end` block for `let ... else`.
        else_body: Option<Vec<Stmt>>,
    },
    Assign {
        target: Vec<Token>,
        op: String,
        value: Expr,
    },
    Expr(Expr),
    Return(Option<Expr>),
    Break(Option<Expr>),
    Continue(Option<Expr>),
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        elifs: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
    },
    While {
        label: Option<String>,
        cond: Expr,
        body: Vec<Stmt>,
    },
    ForRange {
        label: Option<String>,
        var: Vec<Token>,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        body: Vec<Stmt>,
    },
    ForIn {
        label: Option<String>,
        var: Vec<Token>,
        iter: Expr,
        body: Vec<Stmt>,
    },
    Loop {
        label: Option<String>,
        body: Vec<Stmt>,
    },
    Repeat {
        body: Vec<Stmt>,
        until: Expr,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<MatchEntry>,
    },
    /// Bare, labeled, or modified block: `['label:] [unsafe|async|async move|const] do ... end`.
    Block {
        label: Option<String>,
        unsafety: bool,
        asyncness: bool,
        mov: bool,
        constness: bool,
        body: Vec<Stmt>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructKind {
    Named(Vec<Member>),
    /// Header already contains the tuple fields, e.g. `Point(i64, i64)`.
    Tuple,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub tokens: Vec<Token>,
    pub is_attribute: bool,
    pub is_comment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchEntry {
    Comment(String),
    Arm(MatchArm),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    /// Pattern and optional guard, e.g. `n if n > 0`.
    pub pattern: Vec<Token>,
    pub body: MatchBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchBody {
    Expr(Expr),
    Block(Vec<Stmt>),
}
