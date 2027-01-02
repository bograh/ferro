//! Name resolution and type checking. Produces `Tables`: side tables keyed
//! by `ExprId` that later stages read alongside the AST.

mod chan;
mod check;
mod closure;
mod dyn_;
pub mod endless;
mod exhaust;
mod expr;
mod for_loop;
pub mod format;
mod generics;
mod go;
mod hints;
mod impls;
mod infer;
mod method;
mod mutex;
mod option;
mod own;
mod packages;
mod pat;
mod public;
mod rc;
mod select;
mod string;
mod tables;
mod test_fns;
mod trait_call;
mod traits;
mod ty;
mod vec;

pub use check::{check, check_with};
pub use format::FmtPiece;
pub use tables::{
    ArgUse, Builtin, CallRes, Capture, CaptureBy, ChanMethod, ClosureInfo, ClosureMode, Coercion,
    EnumFn, FnId, FnInfo, FnSig, FnSource, ForKind, LocalId, LocalInfo, MethodRes, MutexFn,
    ProcessFn, RcFn,
    Res, StringMethod, Tables, TimeFn, TraitItem, VecFn, VecMethod,
};
pub use test_fns::find_tests;
pub use traits::{
    Bound, ImplDef, ImplId, ImplSource, Missing, Op, OpImpl, TraitDef, TraitId, TraitMethod, TyCtor,
};
pub use ty::{
    AdtDef, AdtId, AdtKind, AdtTemplate, BuiltinEnum, ChanEnd, FieldDef, FloatTy, FnTy, Home,
    IntTy, ParamDef, ParamId, TemplateId, Ty, TyCtx, TyKind, VariantDef,
};
