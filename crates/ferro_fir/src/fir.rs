use ferro_diag::Span;
pub use ferro_sema::{FloatTy, FmtPiece, IntTy, Ty, TyCtx, TyKind};
pub use ferro_syntax::ast::{BinOp, UnOp};

/// A local slot. `Local(0)` is the return value; `Local(1..=param_count)`
/// are the parameters; the rest are `let` bindings and temporaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Local(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);

/// A memory location. Plan 2 adds field and index projections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub local: Local,
}

/// A constant value. Its type is carried by the enclosing `Operand::Const`.
#[derive(Clone, Debug, PartialEq)]
pub enum Const {
    /// Any integer type; the value is always within the type's range.
    Int(i128),
    Float(f64),
    Bool(bool),
    Char(char),
    Unit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Copy(Place),
    Const(Const, Ty),
}

impl Operand {
    pub fn unit() -> Operand {
        Operand::Const(Const::Unit, Ty::UNIT)
    }

    pub fn bool(b: bool) -> Operand {
        Operand::Const(Const::Bool(b), Ty::BOOL)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Never `And`/`Or`: those are lowered to branches. Both operands have
    /// the same type, except that a shift amount may be any integer type.
    Binary(BinOp, Operand, Operand),
    Unary(UnOp, Operand),
    /// A primitive conversion (`x.as_T()`) to the given type.
    Cast(Operand, Ty),
}

#[derive(Clone, Debug)]
pub struct Statement {
    pub kind: StatementKind,
    /// Source location, used for overflow and division panics.
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StatementKind {
    Assign(Place, Rvalue),
}

#[derive(Clone, Debug)]
pub enum Callee {
    /// Index into `FirModule::fns` (equal to the callee's `FnId`).
    Fn(usize),
    Print {
        pieces: Vec<FmtPiece>,
        newline: bool,
        stderr: bool,
    },
    Panic {
        message: String,
    },
}

#[derive(Clone, Debug)]
pub enum Terminator {
    Goto(BlockId),
    Branch {
        cond: Operand,
        then_bb: BlockId,
        else_bb: BlockId,
    },
    /// `target` is `None` for calls that never return (`panic`).
    Call {
        callee: Callee,
        args: Vec<Operand>,
        dest: Place,
        target: Option<BlockId>,
        span: Span,
    },
    Return,
    Unreachable,
}

#[derive(Clone, Debug)]
pub struct BasicBlock {
    pub stmts: Vec<Statement>,
    pub term: Terminator,
}

#[derive(Clone, Debug)]
pub struct LocalDecl {
    pub ty: Ty,
    /// Source name for user variables; `None` for temporaries.
    pub name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FirFn {
    pub name: String,
    pub param_count: usize,
    pub ret_ty: Ty,
    pub locals: Vec<LocalDecl>,
    pub blocks: Vec<BasicBlock>,
}

impl FirFn {
    pub fn local_ty(&self, l: Local) -> Ty {
        self.locals[l.0 as usize].ty
    }

    pub fn operand_ty(&self, op: &Operand) -> Ty {
        match op {
            Operand::Copy(p) => self.local_ty(p.local),
            Operand::Const(_, ty) => *ty,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FirModule {
    /// Indexed by `FnId`.
    pub fns: Vec<FirFn>,
    /// Index of `main` in `fns`.
    pub main: usize,
    /// Every type the program uses; `Ty` ids in the FIR index into it.
    pub tcx: TyCtx,
}
