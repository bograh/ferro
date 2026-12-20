use std::collections::HashMap;

use ferro_diag::Span;
use ferro_syntax::Symbol;
use ferro_syntax::ast::ExprId;

use crate::{FmtPiece, Ty};

/// Index into `Tables::locals`. Unique across the whole module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

/// Index into `Tables::fns`; equal to the function's position among the
/// module's `fn` items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FnId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Println,
    Eprintln,
    Panic,
}

/// What a `Name` expression refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Res {
    Local(LocalId),
    Fn(FnId),
    Builtin(Builtin),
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
    pub sig: FnSig,
    /// One local per parameter, in order.
    pub params: Vec<LocalId>,
    /// Index into `Module::items`.
    pub item: usize,
    pub span: Span,
}

#[derive(Debug, Default)]
pub struct Tables {
    pub fns: Vec<FnInfo>,
    pub locals: Vec<LocalInfo>,
    /// Type of every expression, indexed by `ExprId`.
    pub expr_ty: Vec<Ty>,
    /// Resolution of every `Name` expression.
    pub res: HashMap<ExprId, Res>,
    /// The local introduced by each `let`/`var`, keyed by its initializer.
    pub let_local: HashMap<ExprId, LocalId>,
    /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
    pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
    pub main_fn: Option<FnId>,
}

impl Tables {
    pub fn ty(&self, e: ExprId) -> Ty {
        self.expr_ty[e.0 as usize]
    }

    pub fn local(&self, id: LocalId) -> &LocalInfo {
        &self.locals[id.0 as usize]
    }
}
