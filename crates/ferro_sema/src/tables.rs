use std::collections::HashMap;

use ferro_diag::Span;
use ferro_syntax::Symbol;
use ferro_syntax::ast::{ExprId, FnDecl, Item, Module, PatId};

use crate::{FmtPiece, Ty, TyCtx};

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
}

impl FnSource {
    pub fn decl(self, m: &Module) -> &FnDecl {
        match self {
            FnSource::Item(i) => match &m.items[i] {
                Item::Fn(f) => f,
                _ => panic!("item {i} is not a function"),
            },
        }
    }
}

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

/// What a `receiver.name(args)` expression does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodRes {
    /// `x.as_T()`: a primitive conversion to the given type.
    Cast(Ty),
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
    /// Resolution of every `Name` expression.
    pub res: HashMap<ExprId, Res>,
    /// Resolution of every `MethodCall` expression.
    pub method: HashMap<ExprId, MethodRes>,
    /// Type of every pattern, indexed by `PatId`.
    pub pat_ty: Vec<Ty>,
    /// The local introduced by each binding pattern.
    pub pat_local: HashMap<PatId, LocalId>,
    /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
    pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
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
}
