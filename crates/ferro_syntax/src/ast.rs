//! The abstract syntax tree. Expressions and patterns live in arenas inside
//! `Module` and are referred to by `ExprId` / `PatId`, so later stages can
//! attach information (types, resolutions) in side tables indexed by id.

use ferro_diag::{FileId, Span};

use crate::Symbol;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExprId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PatId(pub u32);

/// Which package of the program: its index there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackageId(pub u32);

impl PackageId {
    /// The package that the program starts in: the one with `main`.
    pub const ROOT: PackageId = PackageId(0);
}

/// Where an item is declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub package: PackageId,
    pub file: FileId,
}

/// The syntax trees of all files of a program. The files share the arenas,
/// so an id is unique in the program.
#[derive(Debug, Default)]
pub struct Module {
    /// The path of each package, such as `app.text`, by its id. Empty for a
    /// program that only has the root package and no imports.
    pub packages: Vec<String>,
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
    /// The origin of each item, by its index in `items`.
    pub origins: Vec<Origin>,
    pub exprs: Vec<Expr>,
    pub pats: Vec<Pat>,
}

impl Module {
    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id.0 as usize]
    }

    pub fn alloc(&mut self, kind: ExprKind, span: Span) -> ExprId {
        let id = ExprId(self.exprs.len() as u32);
        self.exprs.push(Expr { kind, span });
        id
    }

    pub fn pat(&self, id: PatId) -> &Pat {
        &self.pats[id.0 as usize]
    }

    pub fn alloc_pat(&mut self, kind: PatKind, span: Span) -> PatId {
        let id = PatId(self.pats.len() as u32);
        self.pats.push(Pat { kind, span });
        id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ident {
    pub sym: Symbol,
    pub span: Span,
}

/// `Name`, or `package.Name` with the name of an import: how types and
/// traits are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path {
    pub package: Option<Ident>,
    pub name: Ident,
}

impl Path {
    pub fn span(self) -> Span {
        match self.package {
            Some(package) => package.span.to(self.name.span),
            None => self.name.span,
        }
    }
}

impl From<Ident> for Path {
    fn from(name: Ident) -> Path {
        Path {
            package: None,
            name,
        }
    }
}

/// `import a.b.c` or `import a.b.c as t`
#[derive(Debug)]
pub struct Import {
    /// Never empty.
    pub path: Vec<Ident>,
    pub alias: Option<Ident>,
    pub origin: Origin,
    /// The package at `path`. The parser doesn't look for it: whoever reads
    /// the files fills this in. `None` if there is no such package, which
    /// has been reported then.
    pub target: Option<PackageId>,
    /// Set after an error in the path, which isn't worth looking for.
    pub incomplete: bool,
    pub span: Span,
}

impl Import {
    /// The name that the file uses for the package.
    pub fn name(&self) -> Ident {
        let last = self.path.last().expect("a path has a part");
        self.alias.unwrap_or(*last)
    }
}

#[derive(Debug)]
pub enum Item {
    Fn(FnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Impl(ImplDecl),
    Trait(TraitDecl),
}

/// `T` or `T: A + B` in the brackets of `fn f[..]`, `type S[..]` or
/// `impl[..]`.
#[derive(Debug)]
pub struct GenericParam {
    pub name: Ident,
    pub bounds: Vec<Path>,
}

/// `type Name[T] enum { A, B(x: T, ...) ... }`
#[derive(Debug)]
pub struct EnumDecl {
    /// Marked `pub`.
    pub public: bool,
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    pub variants: Vec<VariantDecl>,
    pub span: Span,
}

/// `Name` (a unit variant) or `Name(field: Type, ...)`.
#[derive(Debug)]
pub struct VariantDecl {
    pub name: Ident,
    pub fields: Vec<FieldDecl>,
}

/// `trait Name { fn ... }`
#[derive(Debug)]
pub struct TraitDecl {
    /// Marked `pub`.
    pub public: bool,
    pub name: Ident,
    /// A function without a body is one that every impl must have.
    pub fns: Vec<FnDecl>,
    /// Set if the parser had to leave something out, after an error. Then
    /// it isn't an error that something is missing here.
    pub incomplete: bool,
    pub span: Span,
}

/// `impl Name { fn ... }`, `impl[T] Name[T] { fn ... }` or
/// `impl Trait for Type { fn ... }`
#[derive(Debug)]
pub struct ImplDecl {
    pub generics: Vec<GenericParam>,
    /// The trait before `for`.
    pub trait_name: Option<Path>,
    /// Any type after `for`. Without a trait, always `Named` or `Generic`,
    /// and never `Self`.
    pub ty: TypeExpr,
    pub fns: Vec<FnDecl>,
    /// As in `TraitDecl`.
    pub incomplete: bool,
    pub span: Span,
}

/// `type Name[T] struct { field: Type ... }`
#[derive(Debug)]
pub struct StructDecl {
    /// Marked `pub`.
    pub public: bool,
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    pub fields: Vec<FieldDecl>,
    pub span: Span,
}

#[derive(Debug)]
pub struct FieldDecl {
    /// Marked `pub`. Never set for the field of a variant, which is as
    /// public as its enum.
    pub public: bool,
    pub name: Ident,
    pub ty: TypeExpr,
}

#[derive(Debug)]
pub struct FnDecl {
    /// Marked `pub`. Never set for the function of a trait or of its impl,
    /// which is as public as the trait.
    pub public: bool,
    pub name: Ident,
    /// The function's own parameters, without those of its `impl`.
    pub generics: Vec<GenericParam>,
    /// `self`, `&self` or `&mut self` as the first parameter.
    pub receiver: Option<Receiver>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// `None` only in a `trait`.
    pub body: Option<Block>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverKind {
    /// `self`: the method takes the value.
    Value,
    /// `&self`
    Ref,
    /// `&mut self`
    RefMut,
}

#[derive(Clone, Copy, Debug)]
pub struct Receiver {
    pub kind: ReceiverKind,
    pub span: Span,
}

#[derive(Debug)]
pub struct Param {
    pub name: Ident,
    pub ty: TypeExpr,
}

#[derive(Clone, Debug)]
pub struct TypeExpr {
    pub kind: TypeExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TypeExprKind {
    Named(Path),
    Unit,
    /// `(A, B)`; `(A,)` is a one-element tuple.
    Tuple(Vec<TypeExpr>),
    /// `&T` (`false`) or `&mut T` (`true`).
    Ref(bool, Box<TypeExpr>),
    /// `Name[A, B]`: a type with type arguments, such as `Box[Node]`.
    Generic(Path, Vec<TypeExpr>),
    /// `fn(A) -> B`, or `mut fn(A) -> B` (`mutable`): a function. `&fn(A)`
    /// and `&mut fn(A)` are a `Ref` of one that isn't `mutable`.
    Fn {
        mutable: bool,
        params: Vec<TypeExpr>,
        ret: Option<Box<TypeExpr>>,
    },
    /// `dyn Trait`
    Dyn(Path),
    /// `!`: the result of a function that never returns. It is allowed
    /// only as a result type; the type checker reports it elsewhere.
    Never,
}

#[derive(Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// The final expression without a trailing `;`; it is the block's value.
    pub tail: Option<ExprId>,
    pub span: Span,
}

#[derive(Debug)]
pub enum Stmt {
    /// `let pat = init` or `var pat = init` (`mutable`: every binding in
    /// `pat` is mutable).
    Let {
        pat: PatId,
        mutable: bool,
        ty: Option<TypeExpr>,
        init: ExprId,
        span: Span,
    },
    Expr(ExprId),
}

#[derive(Debug)]
pub struct FieldInit {
    pub name: Ident,
    pub value: ExprId,
}

#[derive(Debug)]
pub struct Pat {
    pub kind: PatKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum PatKind {
    /// `_`
    Wild,
    /// A name that binds the matched value. The flag is true for
    /// `var x`, which makes this one binding mutable.
    Binding(Ident, bool),
    /// `(p, q)`; `(p,)` is a one-element tuple pattern.
    Tuple(Vec<PatId>),
    /// `1`, `-1`, `'a'`, `true`
    Lit(PatLit),
    /// `lo..=hi`, inclusive at both ends.
    Range(PatLit, PatLit),
    /// `V(p, ...)`, `E.V(p, ...)` or `E.V` (`args` is `None` without
    /// parentheses). `E` may have a package, as in `t.E.V`. A bare `V` parses as a `Binding`; the type checker
    /// decides whether it names a unit variant.
    Variant {
        enum_name: Option<Path>,
        name: Ident,
        args: Option<Vec<PatId>>,
    },
    /// `Name { f: p, g, .. }`; the shorthand `g` is stored as `g: g`.
    /// `rest` is true when `..` ends the field list.
    Struct {
        name: Path,
        fields: Vec<FieldPat>,
        rest: bool,
    },
    /// `p | q | ...`
    Or(Vec<PatId>),
}

/// A literal in a pattern. Integer literals carry their sign.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PatLit {
    Int(i128),
    Char(char),
    Bool(bool),
}

#[derive(Debug)]
pub struct FieldPat {
    pub name: Ident,
    pub pat: PatId,
}

/// `pat if guard => body` in a `match`.
#[derive(Debug)]
pub struct Arm {
    pub pat: PatId,
    pub guard: Option<ExprId>,
    pub body: ExprId,
}

/// An arm of a `select`.
#[derive(Debug)]
pub struct SelectArm {
    pub kind: SelectArmKind,
    pub body: ExprId,
    /// What stands before `=>`.
    pub head: Span,
}

#[derive(Debug)]
pub enum SelectArmKind {
    /// `pat = expr`, where `expr` should be `rx.recv()`.
    Recv(PatId, ExprId),
    /// `default`: runs when no receiver is ready.
    Default,
    /// Something else before `=>`, such as `tx.send(v)` (E0603).
    Other(ExprId),
}

impl SelectArmKind {
    /// The expression before `=>`, if there is one.
    pub fn head(&self) -> Option<ExprId> {
        match *self {
            SelectArmKind::Recv(_, e) | SelectArmKind::Other(e) => Some(e),
            SelectArmKind::Default => None,
        }
    }
}

#[derive(Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind {
    Int(u64),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(String),
    Unit,
    Name(Symbol),
    Unary(UnOp, ExprId),
    /// `&e` (`false`) or `&mut e` (`true`).
    Ref(bool, ExprId),
    /// `*e`: the value a reference points to.
    Deref(ExprId),
    Binary(BinOp, ExprId, ExprId),
    /// `lhs = rhs` (op is `None`) or `lhs op= rhs`.
    Assign(Option<BinOp>, ExprId, ExprId),
    Call(ExprId, Vec<ExprId>),
    /// `receiver.name(args)`
    MethodCall(ExprId, Ident, Vec<ExprId>),
    /// `base.name`
    Field(ExprId, Ident),
    /// `(a, b)`; `(a,)` is a one-element tuple.
    Tuple(Vec<ExprId>),
    /// `Name { field: value, other }`; the shorthand `other` is stored as
    /// `other: other` (a `Name` expression). The first part is what stands
    /// before the `{`: a `Name`, a `Field` for `package.Name`, or either with
    /// type arguments, as in `Name[int]`, as an `Index` or `TypeArgs`.
    StructLit(ExprId, Vec<FieldInit>),
    /// `base.0`; the span is that of the index.
    TupleField(ExprId, u32, Span),
    /// `e?`: the value inside an `Ok` or `Some`, or an early return of the
    /// `Err` or `None`.
    Try(ExprId),
    /// `base[index]`: an element of a vector, or `f[int]`: one type argument
    /// that is also an expression. The type checker tells them apart by
    /// looking up the name.
    Index(ExprId, ExprId),
    /// `f[int, bool]`: type arguments that can't be an index, because there
    /// are several, a comma follows, or it is a `Type`. Types that are also
    /// expressions stay expressions: `Vec[int]` is an `Index`, `&T` a `Ref`,
    /// `(A, B)` a `Tuple` and `()` is `Unit`.
    TypeArgs(ExprId, Vec<ExprId>),
    /// A type argument that can't be an expression, such as `dyn Shape`, or
    /// `fn(int) -> int` in `f[fn(int) -> int]`.
    Type(TypeExpr),
    /// `fn(x) => x + 1` or `fn(x: int) -> int { x + 1 }`
    Closure(Closure),
    /// `vec[a, b, c]`: a new vector holding the elements.
    VecLit(Vec<ExprId>),
    /// `go f(x)` or `go fn() { ... }`: starts a goroutine. The parser takes
    /// any postfix expression; the type checker wants a call or a closure
    /// without parameters.
    Go(ExprId),
    /// `if cond { then } else <else>` where `else` is a `Block` or `If` expr.
    If(ExprId, Block, Option<ExprId>),
    /// `if let pat = scrutinee { then } else <else>`
    IfLet(PatId, ExprId, Block, Option<ExprId>),
    While(ExprId, Block),
    /// `while let pat = scrutinee { body }`
    WhileLet(PatId, ExprId, Block),
    /// `for pat in target { body }`
    For(PatId, ForTarget, Block),
    /// `match scrutinee { arms }`
    Match(ExprId, Vec<Arm>),
    /// `select { pat = rx.recv() => body ... default => body }`: waits
    /// for one of the receivers. The parser takes any arm with `=` before
    /// its `=>`; the type checker wants a receive (E0603).
    Select(Vec<SelectArm>),
    Loop(Block),
    Block(Block),
    Break(Option<ExprId>),
    Continue,
    Return(Option<ExprId>),
    /// Placeholder produced after a parse error.
    Error,
}

/// A function without a name. Types may be left out where the place it is
/// used in tells them.
#[derive(Debug)]
pub struct Closure {
    pub params: Vec<ClosureParam>,
    /// Only written before a body in braces.
    pub ret: Option<TypeExpr>,
    /// What stands after `=>`, or a `Block`.
    pub body: ExprId,
}

#[derive(Debug)]
pub struct ClosureParam {
    /// `None` for `_`. For a parameter written as a pattern, a hidden name
    /// that no source can write: the body is a `match` on it (see `pat`).
    pub name: Option<Ident>,
    /// `var x`: the parameter is mutable.
    pub mutable: bool,
    pub ty: Option<TypeExpr>,
    /// The name, `_` or the pattern.
    pub span: Span,
    /// A parameter written as a pattern other than a name or `_`, such as
    /// `(k, v)`. The parser makes the closure's body a one-arm `match` of
    /// the hidden parameter against it, around the body as written, so
    /// the pattern follows the rules of `match`.
    pub pat: Option<PatId>,
}

/// What a `for` loop iterates over.
#[derive(Clone, Copy, Debug)]
pub enum ForTarget {
    /// `lo..hi`: the integers from `lo` up to, but not including, `hi`.
    /// With the flag, `lo..=hi`, which includes `hi`. A range is only
    /// allowed here.
    Range(ExprId, ExprId, bool),
    /// Any other expression. The type checker accepts a vector, which the
    /// loop consumes, a reference to one (`&v`, `&mut v`, or a reference
    /// parameter), and a `Receiver` or a reference to one.
    Expr(ExprId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl BinOp {
    pub fn as_str(self) -> &'static str {
        use BinOp::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Rem => "%",
            And => "&&",
            Or => "||",
            BitAnd => "&",
            BitOr => "|",
            BitXor => "^",
            Shl => "<<",
            Shr => ">>",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnOp {
    Neg,
    Not,
}

impl UnOp {
    pub fn as_str(self) -> &'static str {
        match self {
            UnOp::Neg => "-",
            UnOp::Not => "!",
        }
    }
}
