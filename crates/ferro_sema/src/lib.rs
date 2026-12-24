//! Name resolution and type checking. Produces `Tables`: side tables keyed
//! by `ExprId` that later stages read alongside the AST.

mod check;
pub mod endless;
mod exhaust;
mod expr;
mod for_loop;
pub mod format;
mod generics;
mod hints;
mod infer;
mod method;
mod option;
mod own;
mod pat;
mod rc;
mod string;
mod tables;
mod ty;
mod vec;

pub use check::{check, check_with};
pub use format::FmtPiece;
pub use tables::{
    ArgUse, Builtin, CallRes, Coercion, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo,
    MethodRes, RcFn, Res, StringMethod, Tables, VecMethod,
};
pub use ty::{
    AdtDef, AdtId, AdtKind, AdtTemplate, Bound, BuiltinEnum, FieldDef, FloatTy, IntTy, ParamDef,
    ParamId, TemplateId, Ty, TyCtx, TyKind, VariantDef,
};
