//! Interned semantic types. A `Ty` is a small copyable id into a `TyCtx`;
//! two types are equal exactly when their ids are equal.

use std::collections::HashMap;

/// An interned type. Compare with `==`; look up its structure with
/// `TyCtx::kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ty(pub u32);

/// The structure of a type. `Never` is the type of `return`, `break`,
/// `continue` and `panic(...)`; it coerces to every type. `Error` marks an
/// expression whose type could not be determined (an error was already
/// reported).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TyKind {
    Int,
    Bool,
    Unit,
    Never,
    Error,
}

impl Ty {
    pub const INT: Ty = Ty(0);
    pub const BOOL: Ty = Ty(1);
    pub const UNIT: Ty = Ty(2);
    pub const NEVER: Ty = Ty(3);
    pub const ERROR: Ty = Ty(4);
}

/// Owns every type in a program. `TyCtx::new` pre-interns the primitive
/// types at the fixed ids of the `Ty::*` constants.
#[derive(Clone, Debug)]
pub struct TyCtx {
    kinds: Vec<TyKind>,
    map: HashMap<TyKind, Ty>,
}

impl Default for TyCtx {
    fn default() -> Self {
        TyCtx::new()
    }
}

impl TyCtx {
    pub fn new() -> TyCtx {
        let mut tcx = TyCtx {
            kinds: vec![],
            map: HashMap::new(),
        };
        for kind in [
            TyKind::Int,
            TyKind::Bool,
            TyKind::Unit,
            TyKind::Never,
            TyKind::Error,
        ] {
            tcx.intern(kind);
        }
        tcx
    }

    pub fn intern(&mut self, kind: TyKind) -> Ty {
        if let Some(&ty) = self.map.get(&kind) {
            return ty;
        }
        let ty = Ty(self.kinds.len() as u32);
        self.kinds.push(kind.clone());
        self.map.insert(kind, ty);
        ty
    }

    pub fn kind(&self, ty: Ty) -> &TyKind {
        &self.kinds[ty.0 as usize]
    }

    /// The type as written in error messages, e.g. `i64`.
    pub fn display(&self, ty: Ty) -> String {
        match self.kind(ty) {
            TyKind::Int => "i64".into(),
            TyKind::Bool => "bool".into(),
            TyKind::Unit => "()".into(),
            TyKind::Never => "!".into(),
            TyKind::Error => "{error}".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_have_fixed_ids() {
        let mut tcx = TyCtx::new();
        assert_eq!(tcx.intern(TyKind::Int), Ty::INT);
        assert_eq!(tcx.intern(TyKind::Bool), Ty::BOOL);
        assert_eq!(tcx.intern(TyKind::Unit), Ty::UNIT);
        assert_eq!(tcx.intern(TyKind::Never), Ty::NEVER);
        assert_eq!(tcx.intern(TyKind::Error), Ty::ERROR);
        assert_eq!(tcx.display(Ty::INT), "i64");
        assert_eq!(tcx.display(Ty::UNIT), "()");
    }
}
