//! Name resolution and type checking. Produces `Tables`: side tables keyed
//! by `ExprId` that later stages read alongside the AST.

mod check;
pub mod format;
mod tables;
mod ty;

pub use check::{check, check_with};
pub use format::FmtPiece;
pub use tables::{Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Res, Tables};
pub use ty::{Ty, TyCtx, TyKind};
