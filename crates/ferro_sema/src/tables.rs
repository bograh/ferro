use std::collections::HashMap;

use ferro_diag::Span;
use ferro_syntax::Symbol;
use ferro_syntax::ast::{ExprId, ExprKind, FnDecl, Item, Module, PatId, PatKind, ReceiverKind};

use crate::{FmtPiece, ParamId, Ty, TyCtx};

/// Index into `Tables::locals`. Unique across the whole module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

/// Index into `Tables::fns`. Independent of item order: later stages must
/// go through `FnInfo::source` to find a function's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FnId(pub u32);

/// Where a function is declared in the AST.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FnSource {
    /// A top-level `fn`; the index is into `Module::items`.
    Item(usize),
    /// Function `index` of the `impl` block at `Module::items[item]`.
    Method { item: usize, index: usize },
}

impl FnSource {
    pub fn decl(self, m: &Module) -> &FnDecl {
        match self {
            FnSource::Item(i) => match &m.items[i] {
                Item::Fn(f) => f,
                _ => panic!("item {i} is not a function"),
            },
            FnSource::Method { item, index } => match &m.items[item] {
                Item::Impl(imp) => &imp.fns[index],
                _ => panic!("item {item} is not an impl block"),
            },
        }
    }
}

/// A built-in function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Println,
    Eprintln,
    Panic,
    /// `read_line() -> Option[String]`: the next line of standard input,
    /// without its line ending, or `None` at the end of the input.
    ReadLine,
    /// `read_file(path: &String) -> Result[String, String]`: the whole
    /// file, or an error message.
    ReadFile,
}

impl Builtin {
    pub fn args(self) -> ArgUse {
        match self {
            Builtin::Print | Builtin::Println | Builtin::Eprintln => ArgUse::Borrowed,
            Builtin::Panic => ArgUse::Literal,
            Builtin::ReadLine => ArgUse::None,
            Builtin::ReadFile => ArgUse::Params,
        }
    }
}

/// How a call takes the arguments in its parentheses. Every ownership
/// check goes by this, so a new kind of call can't be left out of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgUse {
    /// There are none. Any that are written are reported already
    /// (E0203).
    None,
    /// One string literal. Anything else is reported already (E0215,
    /// E0217).
    Literal,
    /// Moved or copied in. The call keeps the value or returns it, so it
    /// can't be a reference.
    Owned,
    /// Borrowed where they are, without a `&`.
    Borrowed,
    /// As the parameter types say: references are borrows that last until
    /// the call returns, and other values are moved or copied in.
    Params,
}

impl ArgUse {
    /// Whether an argument may be written `&x` or `&mut x` (E0310).
    pub fn allows_refs(self) -> bool {
        match self {
            ArgUse::Borrowed | ArgUse::Params => true,
            ArgUse::None | ArgUse::Literal | ArgUse::Owned => false,
        }
    }
}

/// What a `Name` expression refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Res {
    Local(LocalId),
    Fn(FnId),
    Builtin(Builtin),
}

/// What a `callee(args)` expression calls (see `Tables::call_res`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallRes {
    /// `V(args)`: builds variant `n` of the enum type.
    Variant(Ty, u32),
    Fn(FnId),
    Builtin(Builtin),
    /// A name that can't be called, which is reported already.
    Unresolved,
    /// Any other expression: the call would be to its value. Nothing has
    /// a value that can be called yet, so the type checker rejects these
    /// (E0214) without checking the callee.
    Expr(ExprId),
}

impl CallRes {
    pub fn args(self) -> ArgUse {
        match self {
            CallRes::Fn(_) => ArgUse::Params,
            CallRes::Builtin(b) => b.args(),
            CallRes::Variant(..) | CallRes::Unresolved | CallRes::Expr(_) => ArgUse::Owned,
        }
    }

    /// The callee, if it is an operand of the call: one that is read,
    /// after the arguments, rather than a name for what is called.
    pub fn operand(self) -> Option<ExprId> {
        match self {
            CallRes::Expr(callee) => Some(callee),
            CallRes::Variant(..) | CallRes::Fn(_) | CallRes::Builtin(_) | CallRes::Unresolved => {
                None
            }
        }
    }
}

/// What a `receiver.name(args)` expression does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodRes {
    /// `x.as_T()`: a primitive conversion to the given type.
    Cast(Ty),
    /// `x.m(args)`: a method with a receiver. The receiver is passed first.
    Method(FnId),
    /// `Type.f(args)`: an associated function (no receiver).
    Assoc(FnId),
    /// `x.clone()` on a type without its own `clone` method: a copy of
    /// the receiver, which is borrowed (through any references). A box is
    /// cloned with its contents; the clone of an `Rc` is another handle to
    /// the same contents.
    Clone,
    /// `Box.new(x)`: moves `x` into a new box.
    BoxNew,
    /// `Box.into_inner(b)`: moves the contents out of box `b` and frees
    /// the box.
    BoxInner,
    /// `Rc.new(x)`, `Rc.count(&r)` and the other functions of `Rc`.
    Rc(RcFn),
    /// `std.mem.swap(a, b)`: exchanges the values behind two `&mut T`.
    MemSwap,
    /// `std.mem.replace(dest, v)`: stores `v` behind the `&mut T` `dest`
    /// and returns the value that was there.
    MemReplace,
    /// `std.mem.take(dest)`: returns the value behind the `&mut T` `dest`
    /// and leaves `T`'s empty value there (see `TyCtx::has_empty_value`).
    MemTake,
    /// `String.new()`: an empty string.
    StringNew,
    /// A method of `String`. The receiver is borrowed (through any
    /// references and boxes) as the method says.
    String(StringMethod),
    /// `Vec.new()`: an empty vector.
    VecNew,
    /// A method of `Vec`. The receiver is borrowed (through any
    /// references and boxes) as the method says.
    Vec(VecMethod),
    /// `o.is_some()`, `o.is_none()`, `r.is_ok()` or `r.is_err()`: whether
    /// the receiver, borrowed through any references and boxes, holds the
    /// variant with this index.
    IsVariant(u32),
    /// `x.unwrap()` on an `Option` or `Result`: moves the value out of the
    /// `Some` or `Ok` receiver, and panics on `None` or `Err`.
    Unwrap,
    /// `x.unwrap_or(default)`: the value in the `Some` or `Ok` receiver, or
    /// else `default`. Both are moved in; the one not returned is dropped.
    UnwrapOr,
    /// `r.ok()` or `r.err()`: `Some` of what variant `n` of the `Result`
    /// receiver (which is moved) holds, or else `None`, dropping what the
    /// other variant holds.
    VariantToOption(u32),
}

impl MethodRes {
    /// How the call takes what is written before the `.`, or `None` if
    /// that isn't a value but the name of a type or `std.mem`.
    pub fn receiver(self, t: &Tables) -> Option<ReceiverKind> {
        match self {
            MethodRes::Method(id) => t.fn_info(id).receiver,
            MethodRes::String(m) => Some(m.receiver()),
            MethodRes::Vec(m) => Some(m.receiver()),
            MethodRes::Clone | MethodRes::IsVariant(_) => Some(ReceiverKind::Ref),
            MethodRes::Cast(_)
            | MethodRes::Unwrap
            | MethodRes::UnwrapOr
            | MethodRes::VariantToOption(_) => Some(ReceiverKind::Value),
            MethodRes::Assoc(_)
            | MethodRes::BoxNew
            | MethodRes::BoxInner
            | MethodRes::Rc(_)
            | MethodRes::MemSwap
            | MethodRes::MemReplace
            | MethodRes::MemTake
            | MethodRes::StringNew
            | MethodRes::VecNew => None,
        }
    }

    pub fn args(self) -> ArgUse {
        match self {
            MethodRes::Method(_)
            | MethodRes::Assoc(_)
            | MethodRes::MemSwap
            | MethodRes::MemReplace
            | MethodRes::MemTake
            | MethodRes::String(_)
            | MethodRes::Vec(_) => ArgUse::Params,
            MethodRes::BoxNew | MethodRes::BoxInner | MethodRes::UnwrapOr => ArgUse::Owned,
            MethodRes::Rc(f) => f.args(),
            MethodRes::Cast(_)
            | MethodRes::Clone
            | MethodRes::StringNew
            | MethodRes::VecNew
            | MethodRes::IsVariant(_)
            | MethodRes::Unwrap
            | MethodRes::VariantToOption(_) => ArgUse::None,
        }
    }
}

/// The functions of `Rc`. They are called on the name of the type, so
/// they never hide a method of the contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RcFn {
    /// `Rc.new(x: T) -> Rc[T]`: moves `x` into a new `Rc`.
    New,
    /// `Rc.try_unwrap(r: Rc[T]) -> Result[T, Rc[T]]`: the contents if `r`
    /// is the only handle, or else `r` itself.
    TryUnwrap,
    /// `Rc.ptr_eq(a: &Rc[T], b: &Rc[T]) -> bool`: whether both are handles
    /// to the same value.
    PtrEq,
    /// `Rc.count(r: &Rc[T]) -> int`: the number of handles.
    Count,
}

impl RcFn {
    pub const ALL: [RcFn; 4] = [RcFn::New, RcFn::TryUnwrap, RcFn::PtrEq, RcFn::Count];

    pub fn name(self) -> &'static str {
        match self {
            RcFn::New => "new",
            RcFn::TryUnwrap => "try_unwrap",
            RcFn::PtrEq => "ptr_eq",
            RcFn::Count => "count",
        }
    }

    pub fn named(name: &str) -> Option<RcFn> {
        RcFn::ALL.into_iter().find(|f| f.name() == name)
    }

    pub fn arity(self) -> usize {
        match self {
            RcFn::New | RcFn::TryUnwrap | RcFn::Count => 1,
            RcFn::PtrEq => 2,
        }
    }

    pub fn args(self) -> ArgUse {
        match self {
            RcFn::New | RcFn::TryUnwrap => ArgUse::Owned,
            RcFn::PtrEq | RcFn::Count => ArgUse::Params,
        }
    }
}

/// The methods of `String`, which the runtime implements. Each borrows
/// its receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringMethod {
    /// `len() -> int`: the length in bytes.
    Len,
    /// `is_empty() -> bool`
    IsEmpty,
    /// `push(c: char)`: appends `c`, UTF-8 encoded.
    Push,
    /// `push_str(s: &String)`: appends a copy of `s`.
    PushStr,
    /// `trim() -> String`: a copy without leading and trailing whitespace.
    Trim,
    /// `to_upper() -> String`: a copy with ASCII letters in upper case.
    ToUpper,
    /// `to_lower() -> String`: a copy with ASCII letters in lower case.
    ToLower,
    /// `parse_int() -> Result[int, String]`
    ParseInt,
    /// `parse_float() -> Result[f64, String]`
    ParseFloat,
    /// `chars() -> Vec[char]`: the characters, in order.
    Chars,
    /// `split_whitespace() -> Vec[String]`: the words between runs of
    /// whitespace, without empty ones.
    SplitWhitespace,
}

impl StringMethod {
    pub const ALL: [StringMethod; 11] = [
        StringMethod::Len,
        StringMethod::IsEmpty,
        StringMethod::Push,
        StringMethod::PushStr,
        StringMethod::Trim,
        StringMethod::ToUpper,
        StringMethod::ToLower,
        StringMethod::ParseInt,
        StringMethod::ParseFloat,
        StringMethod::Chars,
        StringMethod::SplitWhitespace,
    ];

    pub fn name(self) -> &'static str {
        match self {
            StringMethod::Len => "len",
            StringMethod::IsEmpty => "is_empty",
            StringMethod::Push => "push",
            StringMethod::PushStr => "push_str",
            StringMethod::Trim => "trim",
            StringMethod::ToUpper => "to_upper",
            StringMethod::ToLower => "to_lower",
            StringMethod::ParseInt => "parse_int",
            StringMethod::ParseFloat => "parse_float",
            StringMethod::Chars => "chars",
            StringMethod::SplitWhitespace => "split_whitespace",
        }
    }

    pub fn named(name: &str) -> Option<StringMethod> {
        StringMethod::ALL.into_iter().find(|m| m.name() == name)
    }

    /// `&mut self` for the methods that change the string, `&self` for
    /// the others.
    pub fn receiver(self) -> ReceiverKind {
        match self {
            StringMethod::Push | StringMethod::PushStr => ReceiverKind::RefMut,
            StringMethod::Len
            | StringMethod::IsEmpty
            | StringMethod::Trim
            | StringMethod::ToUpper
            | StringMethod::ToLower
            | StringMethod::ParseInt
            | StringMethod::ParseFloat
            | StringMethod::Chars
            | StringMethod::SplitWhitespace => ReceiverKind::Ref,
        }
    }
}

/// The methods of `Vec[T]`. Each borrows its receiver. An index out of
/// range panics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VecMethod {
    /// `len() -> int`
    Len,
    /// `is_empty() -> bool`
    IsEmpty,
    /// `push(x: T)`: moves `x` in at the end.
    Push,
    /// `pop() -> Option[T]`: moves the last element out, if there is one.
    Pop,
    /// `insert(i: int, x: T)`: moves `x` in at index `i`, shifting the
    /// elements from `i` on one place up. `i` may be the length.
    Insert,
    /// `remove(i: int) -> T`: moves the element at `i` out, shifting the
    /// ones after it down.
    Remove,
    /// `swap(i: int, j: int)`: exchanges two elements.
    Swap,
    /// `clear()`: drops every element.
    Clear,
    /// `contains(x: &T) -> bool`: whether an element is `==` to `x`. Only
    /// for element types that have `==`.
    Contains,
}

impl VecMethod {
    pub const ALL: [VecMethod; 9] = [
        VecMethod::Len,
        VecMethod::IsEmpty,
        VecMethod::Push,
        VecMethod::Pop,
        VecMethod::Insert,
        VecMethod::Remove,
        VecMethod::Swap,
        VecMethod::Clear,
        VecMethod::Contains,
    ];

    pub fn name(self) -> &'static str {
        match self {
            VecMethod::Len => "len",
            VecMethod::IsEmpty => "is_empty",
            VecMethod::Push => "push",
            VecMethod::Pop => "pop",
            VecMethod::Insert => "insert",
            VecMethod::Remove => "remove",
            VecMethod::Swap => "swap",
            VecMethod::Clear => "clear",
            VecMethod::Contains => "contains",
        }
    }

    pub fn named(name: &str) -> Option<VecMethod> {
        VecMethod::ALL.into_iter().find(|m| m.name() == name)
    }

    /// `&self` for the methods that only look at the vector, `&mut self`
    /// for the others.
    pub fn receiver(self) -> ReceiverKind {
        match self {
            VecMethod::Len | VecMethod::IsEmpty | VecMethod::Contains => ReceiverKind::Ref,
            VecMethod::Push
            | VecMethod::Pop
            | VecMethod::Insert
            | VecMethod::Remove
            | VecMethod::Swap
            | VecMethod::Clear => ReceiverKind::RefMut,
        }
    }
}

/// An argument whose reference type is converted to the parameter's:
/// `&mut T` to `&T`, and through boxes, `&Box[T]` to `&T` and
/// `&mut Box[T]` to `&mut T` or `&T`. An `Rc` is looked through like a
/// box, but only to a `&T`. The argument is passed as a
/// reborrow of the place it points to, with `boxes` more dereferences:
/// `&*r`, `&**l` for `l: &Box[T]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coercion {
    /// How many boxes and `Rc`s to look through after the reference.
    pub boxes: u32,
    /// The parameter type: `&T` or `&mut T`.
    pub to: Ty,
}

#[derive(Clone, Debug)]
pub struct LocalInfo {
    pub name: Symbol,
    pub ty: Ty,
    pub mutable: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub params: Vec<Ty>,
    pub ret: Ty,
}

#[derive(Clone, Debug)]
pub struct FnInfo {
    pub name: Symbol,
    /// Parameter types include the receiver, first.
    pub sig: FnSig,
    /// One local per parameter, in order (the receiver, `self`, first).
    pub params: Vec<LocalId>,
    /// The type of the `impl` block for methods and associated functions.
    pub owner: Option<Ty>,
    /// The type parameters: those of the `impl` block, then the
    /// function's own.
    pub generics: Vec<ParamId>,
    pub receiver: Option<ReceiverKind>,
    pub source: FnSource,
    pub span: Span,
}

#[derive(Debug, Default)]
pub struct Tables {
    pub tcx: TyCtx,
    pub fns: Vec<FnInfo>,
    pub locals: Vec<LocalInfo>,
    /// Type of every expression, indexed by `ExprId`.
    pub expr_ty: Vec<Ty>,
    /// Resolution of every `Name` expression, and of `f[int]` where `f` is
    /// a function.
    pub res: HashMap<ExprId, Res>,
    /// Resolution of every `MethodCall` expression.
    pub method: HashMap<ExprId, MethodRes>,
    /// Enum values built by an expression: `E.V(args)` (a `MethodCall`),
    /// `E.V` (a `Field`), or the unqualified `V(args)` (a `Call`) and `V` (a
    /// `Name`). Maps the expression to the enum type and variant index.
    pub variant: HashMap<ExprId, (Ty, u32)>,
    /// Type of every pattern, indexed by `PatId`.
    pub pat_ty: Vec<Ty>,
    /// The variant matched by each variant pattern (including a bare name
    /// that resolved to a unit variant).
    pub pat_variant: HashMap<PatId, u32>,
    /// The local introduced by each binding pattern.
    pub pat_local: HashMap<PatId, LocalId>,
    /// Call arguments that are passed as a different reference type, by
    /// the argument expression.
    pub coercions: HashMap<ExprId, Coercion>,
    /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
    pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
    /// The type arguments of each call of a generic function or method,
    /// in the order of `FnInfo::generics`, by the `Call` or `MethodCall`.
    pub type_args: HashMap<ExprId, Vec<Ty>>,
    pub main_fn: Option<FnId>,
}

impl Tables {
    pub fn ty(&self, e: ExprId) -> Ty {
        self.expr_ty[e.0 as usize]
    }

    pub fn pat_ty(&self, p: PatId) -> Ty {
        self.pat_ty[p.0 as usize]
    }

    pub fn local(&self, id: LocalId) -> &LocalInfo {
        &self.locals[id.0 as usize]
    }

    pub fn fn_info(&self, id: FnId) -> &FnInfo {
        &self.fns[id.0 as usize]
    }

    /// What the `Call` expression `call`, whose callee is `callee`, calls.
    pub fn call_res(&self, m: &Module, call: ExprId, callee: ExprId) -> CallRes {
        if let Some(&(ty, vi)) = self.variant.get(&call) {
            return CallRes::Variant(ty, vi);
        }
        match self.res.get(&callee) {
            // Also for `f[int]`, a function with type arguments.
            Some(&Res::Fn(id)) => CallRes::Fn(id),
            Some(&Res::Builtin(b)) => CallRes::Builtin(b),
            // Not reached yet: calling a variable is E0214, and the type
            // checker doesn't record what the name is.
            Some(Res::Local(_)) => CallRes::Expr(callee),
            None => match m.expr(callee).kind {
                ExprKind::Name(_) => CallRes::Unresolved,
                _ => CallRes::Expr(callee),
            },
        }
    }

    /// The first binding in `pat` that takes a value that isn't Copy by
    /// value. Matching such a pattern moves the whole scrutinee; bindings
    /// made through a reference are references, which are Copy.
    pub fn moving_binding(&self, m: &Module, pat: PatId) -> Option<PatId> {
        self.binding_where(m, pat, &|ty| !self.tcx.is_copy(ty))
    }

    /// The first binding in `pat` that is a `&mut` reference.
    pub fn mut_ref_binding(&self, m: &Module, pat: PatId) -> Option<PatId> {
        self.binding_where(m, pat, &|ty| {
            matches!(self.tcx.kind(ty), crate::TyKind::Ref(true, _))
        })
    }

    /// The first binding in `pat` whose type satisfies `pred`.
    fn binding_where(&self, m: &Module, pat: PatId, pred: &dyn Fn(Ty) -> bool) -> Option<PatId> {
        match &m.pat(pat).kind {
            PatKind::Binding(_) => {
                let local = self.pat_local.get(&pat)?;
                pred(self.local(*local).ty).then_some(pat)
            }
            PatKind::Tuple(subs) | PatKind::Or(subs) => {
                subs.iter().find_map(|&s| self.binding_where(m, s, pred))
            }
            PatKind::Variant { args, .. } => args
                .iter()
                .flatten()
                .find_map(|&s| self.binding_where(m, s, pred)),
            PatKind::Struct { fields, .. } => fields
                .iter()
                .find_map(|f| self.binding_where(m, f.pat, pred)),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => None,
        }
    }
}
