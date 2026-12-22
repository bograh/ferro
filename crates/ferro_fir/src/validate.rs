//! Structural and type checks over lowered FIR. A failure here is always a
//! compiler bug: the driver runs `validate` after lowering in debug builds
//! of `ferro`, and the FIR tests run it on everything they lower.

use crate::fir::*;

/// Checks every function in `m`. The error names the function and the
/// first problem found.
pub fn validate(m: &FirModule) -> Result<(), String> {
    if m.main >= m.fns.len() {
        return Err(format!("main index {} out of range", m.main));
    }
    for f in &m.fns {
        Validator { m, f }
            .check()
            .map_err(|e| format!("invalid FIR in `{}`: {e}", f.name))?;
    }
    Ok(())
}

struct Validator<'a> {
    m: &'a FirModule,
    f: &'a FirFn,
}

impl Validator<'_> {
    fn check(&self) -> Result<(), String> {
        let f = self.f;
        if f.locals.len() < f.param_count + 1 {
            return Err("fewer locals than return slot + parameters".into());
        }
        if f.locals[0].ty != f.ret_ty {
            return Err("local _0 does not have the return type".into());
        }
        if f.blocks.is_empty() {
            return Err("no basic blocks".into());
        }
        for (i, bb) in f.blocks.iter().enumerate() {
            for s in &bb.stmts {
                self.statement(s).map_err(|e| format!("bb{i}: {e}"))?;
            }
            self.terminator(&bb.term)
                .map_err(|e| format!("bb{i}: {e}"))?;
        }
        Ok(())
    }

    fn ty_name(&self, ty: Ty) -> String {
        self.m.tcx.display(ty)
    }

    fn place_ty(&self, p: &Place) -> Result<Ty, String> {
        let l = p.local.0 as usize;
        if l >= self.f.locals.len() {
            return Err(format!("local _{l} out of range"));
        }
        let mut ty = self.f.locals[l].ty;
        for proj in &p.proj {
            ty = project_ty(&self.m.tcx, ty, *proj).ok_or_else(|| {
                format!(
                    "projection {proj:?} does not apply to `{}` in `{}`",
                    self.ty_name(ty),
                    crate::pretty::place(p)
                )
            })?;
        }
        Ok(ty)
    }

    fn operand_ty(&self, op: &Operand) -> Result<Ty, String> {
        match op {
            Operand::Copy(p) => self.place_ty(p),
            Operand::Move(p) => {
                self.whole_local("move", p)?;
                self.place_ty(p)
            }
            Operand::Const(_, ty) => Ok(*ty),
        }
    }

    /// Moves and consumes take a whole local: sema rejects moving out of a
    /// field or through a reference.
    fn whole_local(&self, what: &str, p: &Place) -> Result<(), String> {
        if p.proj.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{what} of `{}`, which is not a whole local",
                crate::pretty::place(p)
            ))
        }
    }

    fn block(&self, b: BlockId) -> Result<(), String> {
        if (b.0 as usize) < self.f.blocks.len() {
            Ok(())
        } else {
            Err(format!("jump to missing block bb{}", b.0))
        }
    }

    fn expect_ty(&self, what: &str, found: Ty, expected: Ty) -> Result<(), String> {
        if found == expected {
            Ok(())
        } else {
            Err(format!(
                "{what} has type `{}`, expected `{}`",
                self.ty_name(found),
                self.ty_name(expected)
            ))
        }
    }

    fn rvalue_ty(&self, rv: &Rvalue) -> Result<Ty, String> {
        match rv {
            Rvalue::Use(op) => self.operand_ty(op),
            Rvalue::Unary(_, a) => self.operand_ty(a),
            Rvalue::Cast(a, ty) => {
                self.operand_ty(a)?;
                Ok(*ty)
            }
            Rvalue::Ref(mutable, place) => {
                let pointee = self.place_ty(place)?;
                self.m
                    .tcx
                    .lookup(&TyKind::Ref(*mutable, pointee))
                    .ok_or_else(|| {
                        format!(
                            "reference type to `{}` was never interned",
                            self.ty_name(pointee)
                        )
                    })
            }
            Rvalue::Aggregate(ty, ops) => {
                let Some(fields) = field_tys(&self.m.tcx, *ty) else {
                    return Err(format!(
                        "aggregate of `{}`, which has no fields",
                        self.ty_name(*ty)
                    ));
                };
                if fields.len() != ops.len() {
                    return Err(format!(
                        "aggregate `{}` has {} operand(s)",
                        self.ty_name(*ty),
                        ops.len()
                    ));
                }
                for (i, (op, field_ty)) in ops.iter().zip(fields).enumerate() {
                    self.expect_ty(
                        &format!("aggregate field {i}"),
                        self.operand_ty(op)?,
                        field_ty,
                    )?;
                }
                Ok(*ty)
            }
            Rvalue::Clone(place) => self.place_ty(place),
            Rvalue::Discriminant(place) => {
                let ty = self.place_ty(place)?;
                match self.m.tcx.adt_of(ty) {
                    Some((_, def)) if def.is_enum() => Ok(Ty::U32),
                    _ => Err(format!(
                        "discriminant of `{}`, which is not an enum",
                        self.ty_name(ty)
                    )),
                }
            }
            Rvalue::Variant(ty, v, ops) => {
                let Some(fields) = variant_field_tys(&self.m.tcx, *ty, *v) else {
                    return Err(format!("`{}` has no variant {v}", self.ty_name(*ty)));
                };
                if fields.len() != ops.len() {
                    return Err(format!(
                        "variant {v} of `{}` built from {} operand(s)",
                        self.ty_name(*ty),
                        ops.len()
                    ));
                }
                for (i, (op, field_ty)) in ops.iter().zip(fields).enumerate() {
                    self.expect_ty(
                        &format!("variant field {i}"),
                        self.operand_ty(op)?,
                        field_ty,
                    )?;
                }
                Ok(*ty)
            }
            Rvalue::Binary(op, a, b) => {
                let (ta, tb) = (self.operand_ty(a)?, self.operand_ty(b)?);
                if matches!(op, BinOp::Shl | BinOp::Shr) {
                    if !self.m.tcx.is_int(ta) || !self.m.tcx.is_int(tb) {
                        return Err("shift operands must be integers".into());
                    }
                    return Ok(ta);
                }
                self.expect_ty("right operand", tb, ta)?;
                Ok(match op {
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        Ty::BOOL
                    }
                    BinOp::And | BinOp::Or => {
                        return Err("`&&`/`||` must be lowered to branches".into());
                    }
                    _ => ta,
                })
            }
        }
    }

    fn statement(&self, s: &Statement) -> Result<(), String> {
        let (place, rv) = match &s.kind {
            StatementKind::Assign(place, rv) => (place, rv),
            StatementKind::Consume(place) => {
                self.whole_local("consume", place)?;
                return self.place_ty(place).map(|_| ());
            }
        };
        let place_ty = self.place_ty(place)?;
        let rv_ty = self.rvalue_ty(rv)?;
        if place_ty == Ty::NEVER {
            return Ok(());
        }
        self.expect_ty("assigned value", rv_ty, place_ty)
    }

    fn terminator(&self, t: &Terminator) -> Result<(), String> {
        match t {
            Terminator::Goto(b) => self.block(*b),
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                self.expect_ty("branch condition", self.operand_ty(cond)?, Ty::BOOL)?;
                self.block(*then_bb)?;
                self.block(*else_bb)
            }
            Terminator::Return | Terminator::Unreachable => Ok(()),
            Terminator::Call {
                callee,
                args,
                dest,
                target,
                ..
            } => {
                if let Some(t) = target {
                    self.block(*t)?;
                }
                let dest_ty = self.place_ty(dest)?;
                match callee {
                    Callee::Fn(i) => {
                        let Some(g) = self.m.fns.get(*i) else {
                            return Err(format!("call to missing function #{i}"));
                        };
                        if args.len() != g.param_count {
                            return Err(format!(
                                "call to `{}` passes {} argument(s), expected {}",
                                g.name,
                                args.len(),
                                g.param_count
                            ));
                        }
                        for (k, a) in args.iter().enumerate() {
                            let what = format!("argument {k} to `{}`", g.name);
                            self.expect_ty(&what, self.operand_ty(a)?, g.locals[k + 1].ty)?;
                        }
                        if target.is_none() {
                            return Err(format!("call to `{}` has no return block", g.name));
                        }
                        if dest_ty != Ty::NEVER {
                            self.expect_ty("call destination", dest_ty, g.ret_ty)?;
                        }
                        Ok(())
                    }
                    Callee::Print { pieces, .. } => {
                        let placeholders = pieces
                            .iter()
                            .filter(|p| matches!(p, FmtPiece::Arg { .. }))
                            .count();
                        if placeholders != args.len() {
                            return Err("print argument count does not match format".into());
                        }
                        for a in args {
                            self.operand_ty(a)?;
                        }
                        if target.is_none() {
                            return Err("print call has no return block".into());
                        }
                        Ok(())
                    }
                    Callee::Panic { .. } => {
                        if target.is_some() {
                            return Err("panic call must not return".into());
                        }
                        Ok(())
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_diag::Span;

    fn module(f: FirFn) -> FirModule {
        FirModule {
            fns: vec![f],
            main: 0,
            tcx: TyCtx::new(),
        }
    }

    fn unit_fn(stmts: Vec<Statement>, term: Terminator) -> FirFn {
        FirFn {
            name: "main".into(),
            symbol: "f_main".into(),
            param_count: 0,
            ret_ty: Ty::UNIT,
            locals: vec![
                LocalDecl {
                    ty: Ty::UNIT,
                    name: None,
                },
                LocalDecl {
                    ty: Ty::I64,
                    name: Some("x".into()),
                },
            ],
            blocks: vec![BasicBlock { stmts, term }],
        }
    }

    fn assign(local: u32, rv: Rvalue) -> Statement {
        Statement {
            kind: StatementKind::Assign(Place::local(Local(local)), rv),
            span: Span::new(0, 0),
        }
    }

    #[test]
    fn accepts_well_formed_fir() {
        let f = unit_fn(
            vec![
                assign(1, Rvalue::Use(Operand::Const(Const::Int(1), Ty::I64))),
                assign(0, Rvalue::Use(Operand::unit())),
            ],
            Terminator::Return,
        );
        assert_eq!(validate(&module(f)), Ok(()));
    }

    #[test]
    fn rejects_type_mismatch_and_bad_targets() {
        let f = unit_fn(
            vec![assign(1, Rvalue::Use(Operand::bool(true)))],
            Terminator::Return,
        );
        assert_eq!(
            validate(&module(f)),
            Err(
                "invalid FIR in `main`: bb0: assigned value has type `bool`, expected `i64`".into()
            )
        );
        let f = unit_fn(vec![], Terminator::Goto(BlockId(7)));
        assert_eq!(
            validate(&module(f)),
            Err("invalid FIR in `main`: bb0: jump to missing block bb7".into())
        );
        let f = unit_fn(
            vec![assign(9, Rvalue::Use(Operand::unit()))],
            Terminator::Return,
        );
        assert_eq!(
            validate(&module(f)),
            Err("invalid FIR in `main`: bb0: local _9 out of range".into())
        );
        let bad_proj = Place::local(Local(1)).project(Proj::Field(0));
        let f = unit_fn(
            vec![Statement {
                kind: StatementKind::Assign(bad_proj, Rvalue::Use(Operand::unit())),
                span: Span::new(0, 0),
            }],
            Terminator::Return,
        );
        assert_eq!(
            validate(&module(f)),
            Err(
                "invalid FIR in `main`: bb0: projection Field(0) does not apply to `i64` in `_1.0`"
                    .into()
            )
        );
    }

    #[test]
    fn moves_take_whole_locals() {
        // `_2: (i64, i64)`, moved whole: fine.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let pair = m.tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::I64]));
        m.fns[0].locals.push(LocalDecl {
            ty: pair,
            name: None,
        });
        let whole = Place::local(Local(2));
        let part = whole.project(Proj::Field(0));
        let consume = |p: &Place| Statement {
            kind: StatementKind::Consume(p.clone()),
            span: Span::new(0, 0),
        };
        m.fns[0].blocks[0].stmts = vec![
            assign(1, Rvalue::Clone(part.clone())),
            assign(2, Rvalue::Use(Operand::Move(whole.clone()))),
            consume(&whole),
        ];
        assert_eq!(validate(&m), Ok(()));
        m.fns[0].blocks[0].stmts = vec![assign(1, Rvalue::Use(Operand::Move(part.clone())))];
        assert_eq!(
            validate(&m),
            Err("invalid FIR in `main`: bb0: move of `_2.0`, which is not a whole local".into())
        );
        m.fns[0].blocks[0].stmts = vec![consume(&part)];
        assert_eq!(
            validate(&m),
            Err("invalid FIR in `main`: bb0: consume of `_2.0`, which is not a whole local".into())
        );
    }

    #[test]
    fn checks_references() {
        // `_2: &mut i64`; `_2 = &mut _1` then `*_2 = 5` is fine.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let ref_ty = m.tcx.intern(TyKind::Ref(true, Ty::I64));
        let f = &mut m.fns[0];
        f.locals.push(LocalDecl {
            ty: ref_ty,
            name: None,
        });
        let deref = Place::local(Local(2)).project(Proj::Deref);
        f.blocks[0].stmts = vec![
            assign(2, Rvalue::Ref(true, Place::local(Local(1)))),
            Statement {
                kind: StatementKind::Assign(
                    deref,
                    Rvalue::Use(Operand::Const(Const::Int(5), Ty::I64)),
                ),
                span: Span::new(0, 0),
            },
        ];
        assert_eq!(validate(&m), Ok(()));
        // A shared reference doesn't fit a `&mut` local.
        m.tcx.intern(TyKind::Ref(false, Ty::I64));
        m.fns[0].blocks[0].stmts[0] = assign(2, Rvalue::Ref(false, Place::local(Local(1))));
        assert_eq!(
            validate(&m),
            Err(
                "invalid FIR in `main`: bb0: assigned value has type `&i64`, expected `&mut i64`"
                    .into()
            )
        );
        // Only references can be dereferenced.
        let bad = Place::local(Local(1)).project(Proj::Deref);
        m.fns[0].blocks[0].stmts = vec![assign(0, Rvalue::Use(Operand::Copy(bad)))];
        assert_eq!(
            validate(&m),
            Err(
                "invalid FIR in `main`: bb0: projection Deref does not apply to `i64` in `(*_1)`"
                    .into()
            )
        );
    }
}
