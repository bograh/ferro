//! Structural and type checks over lowered FIR. A failure here is always a
//! compiler bug: the driver runs `validate` after lowering, and again after
//! specialization, in debug builds of `ferro`, and the FIR tests run it on
//! everything they lower.
//!
//! A function may use only its own type parameters. So specialized FIR,
//! where no function has any, passes only if no parameter is left in it.

use std::cell::RefCell;

use ferro_sema::BuiltinEnum;
use ferro_syntax::ast::ReceiverKind;

use crate::fir::*;

/// Checks every function in `m`. The error names the function and the
/// first problem found.
pub fn validate(m: &FirModule) -> Result<(), String> {
    if m.main >= m.fns.len() {
        return Err(format!("main index {} out of range", m.main));
    }
    let subst_tcx = m.has_generics().then(|| RefCell::new(m.tcx.clone()));
    for f in &m.fns {
        let subst_tcx = subst_tcx.as_ref();
        Validator { m, f, subst_tcx }
            .check()
            .map_err(|e| format!("invalid FIR in `{}`: {e}", f.full_name(&m.tcx)))?;
    }
    Ok(())
}

struct Validator<'a> {
    m: &'a FirModule,
    f: &'a FirFn,
    /// The types of `m` and those that `subst` makes, if any function of
    /// `m` is generic.
    subst_tcx: Option<&'a RefCell<TyCtx>>,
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
        for l in &f.locals {
            self.only_own_params(l.ty)?;
        }
        self.call_targets()?;
        for (i, bb) in f.blocks.iter().enumerate() {
            for s in &bb.stmts {
                self.statement(s).map_err(|e| format!("bb{i}: {e}"))?;
            }
            self.terminator(&bb.term)
                .map_err(|e| format!("bb{i}: {e}"))?;
        }
        Ok(())
    }

    /// The block a call returns to must have the call as its only
    /// predecessor: drop elaboration sets drop flags for the call's
    /// destination at its start.
    fn call_targets(&self) -> Result<(), String> {
        let mut preds = vec![0usize; self.f.blocks.len()];
        for bb in &self.f.blocks {
            for s in bb.term.successors() {
                if let Some(n) = preds.get_mut(s.0 as usize) {
                    *n += 1;
                }
            }
        }
        for (i, bb) in self.f.blocks.iter().enumerate() {
            if let Terminator::Call {
                target: Some(t), ..
            } = bb.term
                && preds.get(t.0 as usize).is_some_and(|&n| n != 1)
            {
                return Err(format!(
                    "bb{i}: call returns to bb{}, which has other predecessors",
                    t.0
                ));
            }
        }
        Ok(())
    }

    fn ty_name(&self, ty: Ty) -> String {
        match self.subst_tcx {
            Some(tcx) => tcx.borrow().display(ty),
            None => self.m.tcx.display(ty),
        }
    }

    /// `ty`, a type in the declaration of `g`, as it is in a call with the
    /// type arguments `args`.
    fn subst(&self, ty: Ty, g: &FirFn, args: &[Ty]) -> Ty {
        match self.subst_tcx {
            Some(tcx) => {
                let map = g.generics.iter().copied().zip(args.iter().copied());
                tcx.borrow_mut().subst(ty, &map.collect())
            }
            None => ty,
        }
    }

    /// Types may mention the type parameters of the function they are in,
    /// but no others.
    fn only_own_params(&self, ty: Ty) -> Result<(), String> {
        if !self.m.tcx.has_param(ty) {
            return Ok(());
        }
        let units = vec![Ty::UNIT; self.f.generics.len()];
        // Without generic functions there is no `subst_tcx`, and `ty` stays
        // as it is.
        let closed = self.subst(ty, self.f, &units);
        let left = match self.subst_tcx {
            Some(tcx) => tcx.borrow().has_param(closed),
            None => true,
        };
        if left {
            return Err(format!(
                "type `{}` mentions a parameter that isn't the function's own",
                self.ty_name(ty)
            ));
        }
        Ok(())
    }

    /// The type arguments `args` of a call of `g`: one for each parameter,
    /// with what its bounds ask for, and no reference among them.
    fn type_args(&self, g: &FirFn, args: &[Ty]) -> Result<(), String> {
        let tcx = &self.m.tcx;
        if args.len() != g.generics.len() {
            return Err(format!(
                "call to `{}` passes {} type argument(s), expected {}",
                g.name,
                args.len(),
                g.generics.len()
            ));
        }
        for (&arg, &p) in args.iter().zip(&g.generics) {
            self.only_own_params(arg)?;
            let bad = |what: String| {
                let arg = self.ty_name(arg);
                Err(format!("type argument `{arg}` of `{}` {what}", g.name))
            };
            if tcx.contains_ref(arg) {
                return bad("holds a reference".into());
            }
            for &b in &tcx.param(p).bounds {
                if !self.can(arg, b) {
                    return bad(format!("doesn't satisfy `{b:?}`"));
                }
            }
        }
        Ok(())
    }

    /// Whether values of type `ty` can do what the bound `b` asks for. One
    /// of type `!` is never made.
    fn can(&self, ty: Ty, b: Bound) -> bool {
        ty == Ty::NEVER || self.m.tcx.satisfies(ty, b)
    }

    fn place_ty(&self, p: &Place) -> Result<Ty, String> {
        let l = p.local.0 as usize;
        if l >= self.f.locals.len() {
            return Err(format!("local _{l} out of range"));
        }
        let mut ty = self.f.locals[l].ty;
        for i in p.index_locals() {
            let index_ty = self.place_ty(&Place::local(i))?;
            self.expect_ty("index", index_ty, Ty::I64)?;
        }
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
            Operand::Const(_, ty) => {
                self.only_own_params(*ty)?;
                Ok(*ty)
            }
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

    /// A value of type `!` (`g(1, return n)`) is never made, so it may
    /// stand wherever a value of another type is expected.
    fn expect_ty(&self, what: &str, found: Ty, expected: Ty) -> Result<(), String> {
        if found == expected || found == Ty::NEVER {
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
        let ty = self.checked_rvalue_ty(rv)?;
        self.only_own_params(ty)?;
        Ok(ty)
    }

    fn checked_rvalue_ty(&self, rv: &Rvalue) -> Result<Ty, String> {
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
            Rvalue::Clone(place) => {
                let ty = self.place_ty(place)?;
                if !self.can(ty, Bound::Clone) {
                    return Err(format!("clone of a `{}`", self.ty_name(ty)));
                }
                Ok(ty)
            }
            Rvalue::Str(_) => Ok(Ty::STRING),
            Rvalue::Vec(ty, ops) => {
                let Some(elem) = self.m.tcx.vec_elem(*ty) else {
                    return Err(format!("vector literal of type `{}`", self.ty_name(*ty)));
                };
                for (i, op) in ops.iter().enumerate() {
                    self.expect_ty(&format!("vector element {i}"), self.operand_ty(op)?, elem)?;
                }
                Ok(*ty)
            }
            Rvalue::BoxNew(op) => {
                let inner = self.operand_ty(op)?;
                self.m.tcx.lookup(&TyKind::Box(inner)).ok_or_else(|| {
                    format!("box type of `{}` was never interned", self.ty_name(inner))
                })
            }
            Rvalue::BoxInner(op) => {
                let ty = self.operand_ty(op)?;
                self.m.tcx.box_inner(ty).ok_or_else(|| {
                    format!("contents of `{}`, which is not a box", self.ty_name(ty))
                })
            }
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
                    let int = |ty| ty == Ty::NEVER || self.m.tcx.is_int(ty);
                    if !int(ta) || !int(tb) {
                        return Err("shift operands must be integers".into());
                    }
                    return Ok(ta);
                }
                // After a left operand of type `!`, the rest never runs.
                let ta = if ta == Ty::NEVER { tb } else { ta };
                self.expect_ty("right operand", tb, ta)?;
                // Values that must be dropped are read where they are.
                // Specialized code also reads others so.
                if self.m.tcx.needs_drop(ta) {
                    for x in [a, b] {
                        if matches!(x, Operand::Move(_)) {
                            return Err(format!(
                                "`{}` on `{}` moves an operand",
                                op.as_str(),
                                self.ty_name(ta)
                            ));
                        }
                    }
                }
                let applies = match op {
                    BinOp::Eq | BinOp::Ne => self.can(ta, Bound::Eq),
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => self.can(ta, Bound::Ord),
                    BinOp::Add => ta == Ty::STRING || !self.m.tcx.needs_drop(ta),
                    BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::Rem
                    | BinOp::BitAnd
                    | BinOp::BitOr
                    | BinOp::BitXor
                    | BinOp::Shl
                    | BinOp::Shr
                    | BinOp::And
                    | BinOp::Or => !self.m.tcx.needs_drop(ta),
                };
                if !applies {
                    return Err(format!("`{}` on `{}`", op.as_str(), self.ty_name(ta)));
                }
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

    /// A call of the `String` method `m`: the receiver reference, then
    /// the method's arguments, and a destination for what it returns.
    fn string_call(&self, m: StringMethod, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let name = format!("String.{}", m.name());
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let ref_to_string = |ty: Ty, mutable: bool| tcx.pointee(ty) == Some((Ty::STRING, mutable));
        let receiver_mut = m.receiver() == ReceiverKind::RefMut;
        // A `!` argument (`s.push_str(&(return))`) is never passed.
        let args_ok = match (m, tys.as_slice()) {
            (StringMethod::Push, [r, c]) => {
                ref_to_string(*r, receiver_mut) && (*c == Ty::CHAR || *c == Ty::NEVER)
            }
            (StringMethod::PushStr, [r, s]) => {
                ref_to_string(*r, receiver_mut) && (ref_to_string(*s, false) || *s == Ty::NEVER)
            }
            (StringMethod::Push | StringMethod::PushStr, _) => false,
            (_, [r]) => ref_to_string(*r, receiver_mut),
            _ => false,
        };
        if !args_ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!(
                "call to `{name}` with arguments ({})",
                tys.join(", ")
            ));
        }
        let parsed = |value: Ty| {
            tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Result)
                && tcx.builtin_payload(dest_ty, BuiltinEnum::OK) == Some(value)
                && tcx.builtin_payload(dest_ty, BuiltinEnum::ERR) == Some(Ty::STRING)
        };
        let dest_ok = match m {
            StringMethod::Len => dest_ty == Ty::I64,
            StringMethod::IsEmpty => dest_ty == Ty::BOOL,
            StringMethod::Push | StringMethod::PushStr => dest_ty == Ty::UNIT,
            StringMethod::Trim | StringMethod::ToUpper | StringMethod::ToLower => {
                dest_ty == Ty::STRING
            }
            StringMethod::ParseInt => parsed(Ty::I64),
            StringMethod::ParseFloat => parsed(Ty::F64),
            StringMethod::Chars => tcx.vec_elem(dest_ty) == Some(Ty::CHAR),
            StringMethod::SplitWhitespace => tcx.vec_elem(dest_ty) == Some(Ty::STRING),
        };
        if !dest_ok {
            return Err(format!(
                "call to `{name}` returns into a `{}`",
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    /// A call of `read_line()` or `read_file(path)`: no arguments or a
    /// `&String`, and a destination of type `Option[String]` or
    /// `Result[String, String]`.
    fn io_call(&self, callee: &Callee, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let payload = |vi: u32| tcx.builtin_payload(dest_ty, vi) == Some(Ty::STRING);
        let (name, args_ok, dest_ok) = match callee {
            Callee::ReadLine => (
                "read_line",
                tys.is_empty(),
                tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Option)
                    && payload(BuiltinEnum::SOME),
            ),
            _ => (
                "read_file",
                // `read_file(&(return 1))` is never called.
                matches!(tys.as_slice(), [p] if *p == Ty::NEVER
                    || tcx.pointee(*p) == Some((Ty::STRING, false))),
                tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Result)
                    && payload(BuiltinEnum::OK)
                    && payload(BuiltinEnum::ERR),
            ),
        };
        if !args_ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!(
                "call to `{name}` with arguments ({})",
                tys.join(", ")
            ));
        }
        if !dest_ok {
            return Err(format!(
                "call to `{name}` returns into a `{}`",
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    /// A call of the `Vec` method `m`: the receiver reference, then the
    /// method's arguments, and a destination for what it returns.
    fn vec_call(&self, m: VecMethod, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let name = format!("Vec.{}", m.name());
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let receiver = tys.first().and_then(|r| tcx.pointee(*r));
        let Some((vec_ty, mutable)) = receiver else {
            return Err(format!("call to `{name}` without a receiver reference"));
        };
        let Some(elem) = tcx.vec_elem(vec_ty) else {
            return Err(format!("call to `{name}` on a `{}`", self.ty_name(vec_ty)));
        };
        // A `!` argument (`v.push(return)`) is never passed.
        let fits = |found: &Ty, wanted: Ty| *found == wanted || *found == Ty::NEVER;
        let (params, ret): (Vec<Ty>, Ty) = match m {
            VecMethod::Len => (vec![], Ty::I64),
            VecMethod::IsEmpty => (vec![], Ty::BOOL),
            VecMethod::Push => (vec![elem], Ty::UNIT),
            VecMethod::Pop => {
                let ok = tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Option)
                    && tcx.builtin_payload(dest_ty, BuiltinEnum::SOME) == Some(elem);
                (vec![], if ok { dest_ty } else { Ty::ERROR })
            }
            VecMethod::Insert => (vec![Ty::I64, elem], Ty::UNIT),
            VecMethod::Remove => (vec![Ty::I64], elem),
            VecMethod::Swap => (vec![Ty::I64, Ty::I64], Ty::UNIT),
            VecMethod::Clear => (vec![], Ty::UNIT),
            VecMethod::Contains => {
                if !self.can(elem, Bound::Eq) {
                    return Err(format!(
                        "call to `{name}` on a `{}`, whose elements have no `==`",
                        self.ty_name(vec_ty)
                    ));
                }
                let r = tcx.lookup(&TyKind::Ref(false, elem)).unwrap_or(Ty::ERROR);
                (vec![r], Ty::BOOL)
            }
        };
        let args_ok = mutable == (m.receiver() == ReceiverKind::RefMut)
            && tys.len() == params.len() + 1
            && tys[1..].iter().zip(&params).all(|(t, p)| fits(t, *p));
        if !args_ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!(
                "call to `{name}` with arguments ({})",
                tys.join(", ")
            ));
        }
        if dest_ty != ret && dest_ty != Ty::NEVER {
            return Err(format!(
                "call to `{name}` returns into a `{}`",
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    /// A call of the `Rc` function `f`: its arguments, and a destination
    /// for what it returns.
    fn rc_call(&self, f: RcFn, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let is_rc_ref = |ty: Ty| match tcx.pointee(ty) {
            Some((rc, false)) => tcx.rc_inner(rc).is_some(),
            _ => false,
        };
        let (args_ok, dest_ok) = match (f, tys.as_slice()) {
            (RcFn::New, &[t]) => (true, tcx.rc_inner(dest_ty) == Some(t)),
            (RcFn::TryUnwrap, &[rc]) => (
                tcx.rc_inner(rc).is_some(),
                tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Result)
                    && tcx.builtin_payload(dest_ty, BuiltinEnum::OK) == tcx.rc_inner(rc)
                    && tcx.builtin_payload(dest_ty, BuiltinEnum::ERR) == Some(rc),
            ),
            (RcFn::PtrEq, &[a, b]) => (is_rc_ref(a) && a == b, dest_ty == Ty::BOOL),
            (RcFn::Count, &[r]) => (is_rc_ref(r), dest_ty == Ty::I64),
            (RcFn::New | RcFn::TryUnwrap | RcFn::PtrEq | RcFn::Count, _) => (false, true),
        };
        if !args_ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!(
                "call to `Rc.{}` with arguments ({})",
                f.name(),
                tys.join(", ")
            ));
        }
        if !dest_ok {
            return Err(format!(
                "call to `Rc.{}` returns into a `{}`",
                f.name(),
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    fn statement(&self, s: &Statement) -> Result<(), String> {
        let (place, rv) = match &s.kind {
            StatementKind::Assign(place, rv) => (place, rv),
            StatementKind::Consume(place) => {
                self.whole_local("consume", place)?;
                return self.place_ty(place).map(|_| ());
            }
            StatementKind::Drop { place, flag } => {
                let ty = self.place_ty(place)?;
                if !self.m.tcx.needs_drop(ty) {
                    return Err(format!(
                        "drop of `{}`, whose type `{}` needs no drop",
                        crate::pretty::place(place),
                        self.ty_name(ty)
                    ));
                }
                if let Some(f) = flag {
                    let flag_ty = self.place_ty(&Place::local(*f))?;
                    self.expect_ty("drop flag", flag_ty, Ty::BOOL)?;
                }
                return Ok(());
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
                    Callee::Fn(i, type_args) => {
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
                        self.type_args(g, type_args)?;
                        for (k, a) in args.iter().enumerate() {
                            let what = format!("argument {k} to `{}`", g.name);
                            let param_ty = self.subst(g.locals[k + 1].ty, g, type_args);
                            self.expect_ty(&what, self.operand_ty(a)?, param_ty)?;
                        }
                        if target.is_none() {
                            return Err(format!("call to `{}` has no return block", g.name));
                        }
                        if dest_ty != Ty::NEVER {
                            let ret_ty = self.subst(g.ret_ty, g, type_args);
                            self.expect_ty("call destination", dest_ty, ret_ty)?;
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
                    Callee::MemSwap | Callee::MemReplace => {
                        let swap = matches!(callee, Callee::MemSwap);
                        let name = if swap {
                            "std.mem.swap"
                        } else {
                            "std.mem.replace"
                        };
                        let [a, b] = args.as_slice() else {
                            return Err(format!("`{name}` takes 2 arguments"));
                        };
                        let a_ty = self.operand_ty(a)?;
                        if a_ty == Ty::NEVER {
                            // `std.mem.replace(return 3, x)` is never called.
                            self.operand_ty(b)?;
                            return Ok(());
                        }
                        let TyKind::Ref(true, value_ty) = *self.m.tcx.kind(a_ty) else {
                            return Err(format!(
                                "first argument to `{name}` has type `{}`, expected a `&mut`",
                                self.ty_name(a_ty)
                            ));
                        };
                        let second = format!("second argument to `{name}`");
                        if swap {
                            self.expect_ty(&second, self.operand_ty(b)?, a_ty)?;
                            self.expect_ty("call destination", dest_ty, Ty::UNIT)?;
                        } else {
                            self.expect_ty(&second, self.operand_ty(b)?, value_ty)?;
                            self.expect_ty("call destination", dest_ty, value_ty)?;
                        }
                        if target.is_none() {
                            return Err(format!("call to `{name}` has no return block"));
                        }
                        Ok(())
                    }
                    Callee::MemTake => {
                        let [a] = args.as_slice() else {
                            return Err("`std.mem.take` takes 1 argument".into());
                        };
                        let a_ty = self.operand_ty(a)?;
                        if a_ty == Ty::NEVER {
                            return Ok(());
                        }
                        let TyKind::Ref(true, value_ty) = *self.m.tcx.kind(a_ty) else {
                            return Err(format!(
                                "argument to `std.mem.take` has type `{}`, expected a `&mut`",
                                self.ty_name(a_ty)
                            ));
                        };
                        if !self.m.tcx.has_empty_value(value_ty) {
                            return Err(format!(
                                "`std.mem.take` of `{}`, which has no empty value",
                                self.ty_name(value_ty)
                            ));
                        }
                        self.expect_ty("call destination", dest_ty, value_ty)?;
                        if target.is_none() {
                            return Err("call to `std.mem.take` has no return block".into());
                        }
                        Ok(())
                    }
                    Callee::String(sm) => {
                        if target.is_none() {
                            return Err(format!(
                                "call to `String.{}` has no return block",
                                sm.name()
                            ));
                        }
                        self.string_call(*sm, args, dest_ty)
                    }
                    Callee::Vec(vm) => {
                        if target.is_none() {
                            return Err(format!("call to `Vec.{}` has no return block", vm.name()));
                        }
                        self.vec_call(*vm, args, dest_ty)
                    }
                    Callee::Rc(f) => {
                        if target.is_none() {
                            return Err(format!("call to `Rc.{}` has no return block", f.name()));
                        }
                        self.rc_call(*f, args, dest_ty)
                    }
                    Callee::ReadLine | Callee::ReadFile => {
                        if target.is_none() {
                            return Err("call to an I/O function has no return block".into());
                        }
                        self.io_call(callee, args, dest_ty)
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
    use ferro_sema::ParamDef;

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
            generics: vec![],
            type_args: vec![],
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
    fn checks_builtin_enums() {
        // `_2: Option[i64]`, `_3: Result[i64, bool]`: their variants are
        // built and read like those of any enum.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let option = m.tcx.option(Ty::I64);
        let result = m.tcx.result(Ty::I64, Ty::BOOL);
        for ty in [option, result] {
            m.fns[0].locals.push(LocalDecl { ty, name: None });
        }
        let some = |v| Rvalue::Variant(option, 1, vec![Operand::Const(Const::Int(v), Ty::I64)]);
        let err = Place::local(Local(3)).project(Proj::VariantField {
            variant: 1,
            field: 0,
        });
        m.fns[0].blocks[0].stmts = vec![
            assign(2, some(1)),
            assign(2, Rvalue::Variant(option, 0, vec![])),
            assign(3, Rvalue::Variant(result, 1, vec![Operand::bool(true)])),
            assign(1, Rvalue::Use(Operand::Copy(err.clone()))),
        ];
        assert_eq!(
            validate(&m),
            Err(
                "invalid FIR in `main`: bb0: assigned value has type `bool`, expected `i64`".into()
            )
        );
        m.fns[0].blocks[0].stmts.pop();
        assert_eq!(validate(&m), Ok(()));
        m.fns[0].blocks[0].stmts =
            vec![assign(2, Rvalue::Variant(option, 0, vec![Operand::unit()]))];
        assert_eq!(
            validate(&m),
            Err(
                "invalid FIR in `main`: bb0: variant 0 of `Option[i64]` built from 1 operand(s)"
                    .into()
            )
        );
        // Neither holds anything that needs dropping.
        m.fns[0].blocks[0].stmts = vec![Statement {
            kind: StatementKind::Drop {
                place: Place::local(Local(2)),
                flag: None,
            },
            span: Span::new(0, 0),
        }];
        assert!(validate(&m).unwrap_err().ends_with("needs no drop"));
    }

    #[test]
    fn checks_boxes_and_drops() {
        // `_2: Box[i64]`, `_3: bool`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let box_ty = m.tcx.intern(TyKind::Box(Ty::I64));
        let f = &mut m.fns[0];
        for ty in [box_ty, Ty::BOOL] {
            f.locals.push(LocalDecl { ty, name: None });
        }
        let b = Place::local(Local(2));
        let drop = |place: Place, flag: Option<Local>| Statement {
            kind: StatementKind::Drop { place, flag },
            span: Span::new(0, 0),
        };
        f.blocks[0].stmts = vec![
            assign(2, Rvalue::BoxNew(Operand::Copy(Place::local(Local(1))))),
            assign(1, Rvalue::Use(Operand::Copy(b.project(Proj::Deref)))),
            drop(b.clone(), Some(Local(3))),
            assign(2, Rvalue::BoxNew(Operand::Const(Const::Int(1), Ty::I64))),
            assign(1, Rvalue::BoxInner(Operand::Move(b.clone()))),
        ];
        assert_eq!(validate(&m), Ok(()));
        m.fns[0].blocks[0].stmts = vec![drop(Place::local(Local(1)), None)];
        assert_eq!(
            validate(&m),
            Err("invalid FIR in `main`: bb0: drop of `_1`, whose type `i64` needs no drop".into())
        );
        m.fns[0].blocks[0].stmts = vec![drop(b.clone(), Some(Local(1)))];
        assert_eq!(
            validate(&m),
            Err("invalid FIR in `main`: bb0: drop flag has type `i64`, expected `bool`".into())
        );
        m.fns[0].blocks[0].stmts = vec![assign(
            1,
            Rvalue::BoxInner(Operand::Copy(Place::local(Local(1)))),
        )];
        assert_eq!(
            validate(&m),
            Err("invalid FIR in `main`: bb0: contents of `i64`, which is not a box".into())
        );
    }

    #[test]
    fn call_targets_have_one_predecessor() {
        let mut f = unit_fn(vec![], Terminator::Return);
        f.blocks = vec![
            BasicBlock {
                stmts: vec![],
                term: Terminator::Call {
                    callee: Callee::Fn(0, vec![]),
                    args: vec![],
                    dest: Place::local(Local(0)),
                    target: Some(BlockId(1)),
                    span: Span::new(0, 0),
                },
            },
            BasicBlock {
                stmts: vec![],
                term: Terminator::Goto(BlockId(1)),
            },
        ];
        assert_eq!(
            validate(&module(f)),
            Err(
                "invalid FIR in `main`: bb0: call returns to bb1, which has other predecessors"
                    .into()
            )
        );
    }

    #[test]
    fn checks_std_mem_calls() {
        // `_2: &mut i64`, `_3: &i64`. `_1 = std.mem.replace(_2, 5)` is
        // fine; swapping with a `&` or replacing with a `bool` is not.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let mut_ref = m.tcx.intern(TyKind::Ref(true, Ty::I64));
        let shared_ref = m.tcx.intern(TyKind::Ref(false, Ty::I64));
        let f = &mut m.fns[0];
        for ty in [mut_ref, shared_ref] {
            f.locals.push(LocalDecl { ty, name: None });
        }
        let call = |callee: Callee, args: Vec<Operand>, dest: u32| Terminator::Call {
            callee,
            args,
            dest: Place::local(Local(dest)),
            target: Some(BlockId(1)),
            span: Span::new(0, 0),
        };
        let r = |l: u32| Operand::Copy(Place::local(Local(l)));
        let five = Operand::Const(Const::Int(5), Ty::I64);
        let with_call = |m: &FirModule, term: Terminator| {
            let mut m = m.clone();
            m.fns[0].blocks = vec![
                BasicBlock {
                    stmts: vec![],
                    term,
                },
                BasicBlock {
                    stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
                    term: Terminator::Return,
                },
            ];
            validate(&m)
        };
        let ok = call(Callee::MemReplace, vec![r(2), five.clone()], 1);
        assert_eq!(with_call(&m, ok), Ok(()));
        let ok = call(Callee::MemSwap, vec![r(2), r(2)], 0);
        assert_eq!(with_call(&m, ok), Ok(()));
        let shared = call(Callee::MemSwap, vec![r(3), r(2)], 0);
        assert_eq!(
            with_call(&m, shared),
            Err("invalid FIR in `main`: bb0: first argument to `std.mem.swap` has type `&i64`, expected a `&mut`".into())
        );
        let wrong = call(Callee::MemReplace, vec![r(2), Operand::bool(true)], 1);
        assert_eq!(
            with_call(&m, wrong),
            Err("invalid FIR in `main`: bb0: second argument to `std.mem.replace` has type `bool`, expected `i64`".into())
        );
    }

    #[test]
    fn checks_rc_calls() {
        // `_2: Rc[i64]`, `_3: &Rc[i64]`, `_4: Result[i64, Rc[i64]]`,
        // `_5: bool`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let rc = m.tcx.intern(TyKind::Rc(Ty::I64));
        let rc_ref = m.tcx.intern(TyKind::Ref(false, rc));
        let result = m.tcx.result(Ty::I64, rc);
        let f = &mut m.fns[0];
        for ty in [rc, rc_ref, result, Ty::BOOL] {
            f.locals.push(LocalDecl { ty, name: None });
        }
        let copy = |l: u32| Operand::Copy(Place::local(Local(l)));
        let mv = |l: u32| Operand::Move(Place::local(Local(l)));
        let check = |f: RcFn, args: Vec<Operand>, dest: u32| {
            let mut m = m.clone();
            m.fns[0].blocks = vec![
                BasicBlock {
                    stmts: vec![],
                    term: Terminator::Call {
                        callee: Callee::Rc(f),
                        args,
                        dest: Place::local(Local(dest)),
                        target: Some(BlockId(1)),
                        span: Span::new(0, 0),
                    },
                },
                BasicBlock {
                    stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
                    term: Terminator::Return,
                },
            ];
            validate(&m)
        };
        assert_eq!(check(RcFn::New, vec![copy(1)], 2), Ok(()));
        assert_eq!(check(RcFn::TryUnwrap, vec![mv(2)], 4), Ok(()));
        assert_eq!(check(RcFn::PtrEq, vec![copy(3), copy(3)], 5), Ok(()));
        assert_eq!(check(RcFn::Count, vec![copy(3)], 1), Ok(()));
        assert_eq!(
            check(RcFn::New, vec![copy(5)], 2),
            Err("invalid FIR in `main`: bb0: call to `Rc.new` returns into a `Rc[i64]`".into())
        );
        assert_eq!(
            check(RcFn::Count, vec![mv(2)], 1),
            Err("invalid FIR in `main`: bb0: call to `Rc.count` with arguments (Rc[i64])".into())
        );
        assert_eq!(
            check(RcFn::TryUnwrap, vec![mv(2)], 1),
            Err("invalid FIR in `main`: bb0: call to `Rc.try_unwrap` returns into a `i64`".into())
        );
    }

    #[test]
    fn checks_strings() {
        // `_2: String`, `_3: &mut String`, `_4: bool`, `_5: &mut i64`,
        // `_6: Result[i64, String]`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let mut_ref = m.tcx.intern(TyKind::Ref(true, Ty::STRING));
        let int_ref = m.tcx.intern(TyKind::Ref(true, Ty::I64));
        let parsed = m.tcx.result(Ty::I64, Ty::STRING);
        let f = &mut m.fns[0];
        for ty in [Ty::STRING, mut_ref, Ty::BOOL, int_ref, parsed] {
            f.locals.push(LocalDecl { ty, name: None });
        }
        let s = || Operand::Copy(Place::local(Local(2)));
        let with = |m: &FirModule, stmts: Vec<Statement>, term: Option<Terminator>| {
            let mut m = m.clone();
            m.fns[0].blocks[0].stmts = stmts;
            if let Some(term) = term {
                m.fns[0].blocks[0].term = term;
                m.fns[0].blocks.push(BasicBlock {
                    stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
                    term: Terminator::Return,
                });
            }
            validate(&m)
        };
        let ok = vec![
            assign(2, Rvalue::Str("hi".into())),
            assign(4, Rvalue::Binary(BinOp::Eq, s(), s())),
            assign(2, Rvalue::Binary(BinOp::Add, s(), s())),
        ];
        assert_eq!(with(&m, ok, None), Ok(()));
        let less = vec![assign(4, Rvalue::Binary(BinOp::Lt, s(), s()))];
        assert_eq!(
            with(&m, less, None),
            Err("invalid FIR in `main`: bb0: `<` on `String`".into())
        );
        let moved = Operand::Move(Place::local(Local(2)));
        let moving = vec![assign(4, Rvalue::Binary(BinOp::Eq, s(), moved))];
        assert_eq!(
            with(&m, moving, None),
            Err("invalid FIR in `main`: bb0: `==` on `String` moves an operand".into())
        );
        let call = |callee: Callee, args: Vec<Operand>, dest: u32| Terminator::Call {
            callee,
            args,
            dest: Place::local(Local(dest)),
            target: Some(BlockId(1)),
            span: Span::new(0, 0),
        };
        let r = |l: u32| Operand::Copy(Place::local(Local(l)));
        let char = Operand::Const(Const::Char('a'), Ty::CHAR);
        let push = call(
            Callee::String(StringMethod::Push),
            vec![r(3), char.clone()],
            0,
        );
        assert_eq!(with(&m, vec![], Some(push)), Ok(()));
        let parse = call(Callee::String(StringMethod::ParseInt), vec![r(3)], 6);
        assert_eq!(
            with(&m, vec![], Some(parse)),
            Err("invalid FIR in `main`: bb0: call to `String.parse_int` with arguments (&mut String)".into())
        );
        let push = call(Callee::String(StringMethod::Push), vec![r(3), char], 4);
        assert_eq!(
            with(&m, vec![], Some(push)),
            Err("invalid FIR in `main`: bb0: call to `String.push` returns into a `bool`".into())
        );
        let take = call(Callee::MemTake, vec![r(3)], 2);
        assert_eq!(with(&m, vec![], Some(take)), Ok(()));
        let take = call(Callee::MemTake, vec![r(5)], 1);
        assert_eq!(
            with(&m, vec![], Some(take)),
            Err(
                "invalid FIR in `main`: bb0: `std.mem.take` of `i64`, which has no empty value"
                    .into()
            )
        );
    }

    #[test]
    fn checks_input_and_files() {
        // `_2: &String`, `_3: &mut String`, `_4: Option[String]`,
        // `_5: Result[String, String]`, `_6: Option[i64]`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let tys = [
            m.tcx.intern(TyKind::Ref(false, Ty::STRING)),
            m.tcx.intern(TyKind::Ref(true, Ty::STRING)),
            m.tcx.option(Ty::STRING),
            m.tcx.result(Ty::STRING, Ty::STRING),
            m.tcx.option(Ty::I64),
        ];
        for ty in tys {
            m.fns[0].locals.push(LocalDecl { ty, name: None });
        }
        m.fns[0].blocks.push(BasicBlock {
            stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
            term: Terminator::Return,
        });
        let with = |callee: Callee, args: Vec<u32>, dest: u32| {
            let mut m = m.clone();
            m.fns[0].blocks[0].term = Terminator::Call {
                callee,
                args: args
                    .into_iter()
                    .map(|l| Operand::Copy(Place::local(Local(l))))
                    .collect(),
                dest: Place::local(Local(dest)),
                target: Some(BlockId(1)),
                span: Span::new(0, 0),
            };
            validate(&m)
        };
        assert_eq!(with(Callee::ReadLine, vec![], 4), Ok(()));
        assert_eq!(with(Callee::ReadFile, vec![2], 5), Ok(()));
        assert_eq!(
            with(Callee::ReadLine, vec![], 6),
            Err(
                "invalid FIR in `main`: bb0: call to `read_line` returns into a `Option[i64]`"
                    .into()
            )
        );
        assert_eq!(
            with(Callee::ReadFile, vec![3], 5),
            Err(
                "invalid FIR in `main`: bb0: call to `read_file` with arguments (&mut String)"
                    .into()
            )
        );
        assert_eq!(
            with(Callee::ReadFile, vec![2], 4),
            Err(
                "invalid FIR in `main`: bb0: call to `read_file` returns into a `Option[String]`"
                    .into()
            )
        );
    }

    #[test]
    fn checks_vectors() {
        // `_1: i64` (an index), `_2: Vec[i64]`, `_3: &mut Vec[i64]`,
        // `_4: Option[i64]`, `_5: bool`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let vec_ty = m.tcx.intern(TyKind::Vec(Ty::I64));
        let mut_ref = m.tcx.intern(TyKind::Ref(true, vec_ty));
        let popped = m.tcx.option(Ty::I64);
        let f = &mut m.fns[0];
        for ty in [vec_ty, mut_ref, popped, Ty::BOOL] {
            f.locals.push(LocalDecl { ty, name: None });
        }
        let with = |m: &FirModule, stmts: Vec<Statement>, term: Option<Terminator>| {
            let mut m = m.clone();
            m.fns[0].blocks[0].stmts = stmts;
            if let Some(term) = term {
                m.fns[0].blocks[0].term = term;
                m.fns[0].blocks.push(BasicBlock {
                    stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
                    term: Terminator::Return,
                });
            }
            validate(&m)
        };
        let int = |v: i128| Operand::Const(Const::Int(v), Ty::I64);
        let elem = Place::local(Local(2)).project(Proj::Index(Local(1)));
        let ok = vec![
            assign(2, Rvalue::Vec(vec_ty, vec![int(1), int(2)])),
            assign(1, Rvalue::Use(Operand::Copy(elem.clone()))),
        ];
        assert_eq!(with(&m, ok, None), Ok(()));
        let wrong = vec![assign(2, Rvalue::Vec(vec_ty, vec![Operand::bool(true)]))];
        assert_eq!(
            with(&m, wrong, None),
            Err(
                "invalid FIR in `main`: bb0: vector element 0 has type `bool`, expected `i64`"
                    .into()
            )
        );
        // The index must be an `i64` local.
        let by_bool = Place::local(Local(2)).project(Proj::Index(Local(5)));
        let read = vec![assign(1, Rvalue::Use(Operand::Copy(by_bool)))];
        assert_eq!(
            with(&m, read, None),
            Err("invalid FIR in `main`: bb0: index has type `bool`, expected `i64`".into())
        );
        let call = |callee: Callee, args: Vec<Operand>, dest: u32| Terminator::Call {
            callee,
            args,
            dest: Place::local(Local(dest)),
            target: Some(BlockId(1)),
            span: Span::new(0, 0),
        };
        let r = || Operand::Copy(Place::local(Local(3)));
        let push = call(Callee::Vec(VecMethod::Push), vec![r(), int(3)], 0);
        assert_eq!(with(&m, vec![], Some(push)), Ok(()));
        let pop = call(Callee::Vec(VecMethod::Pop), vec![r()], 4);
        assert_eq!(with(&m, vec![], Some(pop)), Ok(()));
        let push = call(
            Callee::Vec(VecMethod::Push),
            vec![r(), Operand::bool(true)],
            0,
        );
        assert_eq!(
            with(&m, vec![], Some(push)),
            Err("invalid FIR in `main`: bb0: call to `Vec.push` with arguments (&mut Vec[i64], bool)".into())
        );
        let len = call(Callee::Vec(VecMethod::Len), vec![r()], 5);
        assert_eq!(
            with(&m, vec![], Some(len)),
            Err(
                "invalid FIR in `main`: bb0: call to `Vec.len` with arguments (&mut Vec[i64])"
                    .into()
            )
        );
        let pop = call(Callee::Vec(VecMethod::Pop), vec![r()], 1);
        assert_eq!(
            with(&m, vec![], Some(pop)),
            Err("invalid FIR in `main`: bb0: call to `Vec.pop` returns into a `i64`".into())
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

    #[test]
    fn checks_type_parameters() {
        // `fn f[T: Eq](x: T) -> T`, called as `f[i64](1)`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let param = |m: &mut FirModule, bounds: Vec<Bound>| {
            let p = m.tcx.add_param(ParamDef {
                name: "T".into(),
                span: Span::default(),
                bounds,
            });
            (p, m.tcx.param_ty(p))
        };
        let (tp, t) = param(&mut m, vec![Bound::Eq]);
        let (_, other) = param(&mut m, vec![]);
        let mut f = unit_fn(vec![], Terminator::Return);
        f.name = "f".into();
        f.generics = vec![tp];
        f.param_count = 1;
        f.ret_ty = t;
        f.locals[0].ty = t;
        f.locals[1].ty = t;
        let copy = |l: u32| Operand::Copy(Place::local(Local(l)));
        f.locals.push(LocalDecl {
            ty: Ty::BOOL,
            name: None,
        });
        f.blocks[0].stmts = vec![assign(2, Rvalue::Binary(BinOp::Eq, copy(1), copy(1)))];
        m.fns.push(f);
        let with_call = |m: &FirModule, type_args: Vec<Ty>, arg: Operand| {
            let mut m = m.clone();
            m.fns[0].blocks = vec![
                BasicBlock {
                    stmts: vec![],
                    term: Terminator::Call {
                        callee: Callee::Fn(1, type_args),
                        args: vec![arg],
                        dest: Place::local(Local(1)),
                        target: Some(BlockId(1)),
                        span: Span::new(0, 0),
                    },
                },
                BasicBlock {
                    stmts: vec![],
                    term: Terminator::Return,
                },
            ];
            validate(&m).map_err(|e| e.replace("invalid FIR in `main`: ", ""))
        };
        let five = Operand::Const(Const::Int(5), Ty::I64);
        assert_eq!(with_call(&m, vec![Ty::I64], five.clone()), Ok(()));
        let r = m.tcx.intern(TyKind::Ref(false, Ty::I64));
        for (type_args, message) in [
            (
                vec![],
                "bb0: call to `f` passes 0 type argument(s), expected 1",
            ),
            (
                vec![Ty::BOOL],
                "bb0: argument 0 to `f` has type `i64`, expected `bool`",
            ),
            (
                vec![t],
                "bb0: type `T` mentions a parameter that isn't the function's own",
            ),
            (
                vec![r],
                "bb0: type argument `&i64` of `f` holds a reference",
            ),
            (
                vec![m.tcx.option(Ty::I64)],
                "bb0: type argument `Option[i64]` of `f` doesn't satisfy `Eq`",
            ),
        ] {
            let got = with_call(&m, type_args, five.clone());
            assert_eq!(got, Err(message.into()));
        }
        // No bound: no `<` and no `.clone()`.
        let bad = |rv: Rvalue| {
            let mut m = m.clone();
            m.fns[1].blocks[0].stmts = vec![assign(2, rv)];
            validate(&m).unwrap_err()
        };
        assert_eq!(
            bad(Rvalue::Binary(BinOp::Lt, copy(1), copy(1))),
            "invalid FIR in `f`: bb0: `<` on `T`"
        );
        assert_eq!(
            bad(Rvalue::Clone(Place::local(Local(1)))),
            "invalid FIR in `f`: bb0: clone of a `T`"
        );
        // Only `f` may use its `T`, and nothing the `T` of another one.
        for f in [0, 1] {
            let mut m = m.clone();
            m.fns[f].locals.push(LocalDecl {
                ty: other,
                name: None,
            });
            assert!(
                validate(&m)
                    .unwrap_err()
                    .contains("isn't the function's own")
            );
        }
    }
}
