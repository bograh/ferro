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
    if let Some(main) = m.main.filter(|&i| i >= m.fns.len()) {
        return Err(format!("main index {main} out of range"));
    }
    if let Some(test) = m.tests.iter().find(|&&i| i >= m.fns.len()) {
        return Err(format!("test index {test} out of range"));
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
            if self.m.tcx.dyn_of(l.ty).is_some() {
                return Err(format!("a local of type `{}`", self.ty_name(l.ty)));
            }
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
            if tcx.dyn_of(arg).is_some() && g.trait_method.is_none() {
                return bad("has no known size".into());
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

    /// Whether a value of type `found` can stand where one of type
    /// `expected` is wanted. One of type `!` (`g(1, return n)`) is never
    /// made, and a `fn` can be used as a `mut fn` as it is.
    fn fits(&self, found: Ty, expected: Ty) -> bool {
        found == expected || found == Ty::NEVER || self.m.tcx.same_fn(found, expected)
    }

    fn expect_ty(&self, what: &str, found: Ty, expected: Ty) -> Result<(), String> {
        if self.fits(found, expected) {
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
            Rvalue::FnRef(mutable, place) => {
                let ty = self.place_ty(place)?;
                let owned = self.m.tcx.fn_ty(ty).filter(|f| !f.borrowed);
                let Some(f) = owned.filter(|f| *mutable || !f.mutable) else {
                    let kind = if *mutable { "&mut fn" } else { "&fn" };
                    return Err(format!("`{kind}` of a `{}`", self.ty_name(ty)));
                };
                let mut sig = f.params;
                sig.push(f.ret);
                let mutable = *mutable;
                self.m
                    .tcx
                    .lookup(&TyKind::FnRef { mutable, sig })
                    .ok_or_else(|| {
                        format!("borrowed form of `{}` was never interned", self.ty_name(ty))
                    })
            }
            Rvalue::FnValue { func, args, ty } => {
                self.fn_value(*func, args, *ty, None)?;
                Ok(*ty)
            }
            Rvalue::Closure {
                func,
                args,
                env,
                ty,
            } => {
                self.fn_value(*func, args, *ty, Some(self.operand_ty(env)?))?;
                Ok(*ty)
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
            Rvalue::Dyn(op, ty) => {
                let from = self.operand_ty(op)?;
                let tcx = &self.m.tcx;
                let bound = tcx.dyn_inside(*ty).and_then(|d| tcx.dyn_of(d));
                let held = match (tcx.kind(from), tcx.kind(*ty)) {
                    (TyKind::Box(held), TyKind::Box(_)) | (TyKind::Rc(held), TyKind::Rc(_)) => {
                        Some(*held)
                    }
                    (TyKind::Ref(a, held), TyKind::Ref(b, _)) if a == b => Some(*held),
                    _ => None,
                };
                match (held, bound) {
                    (Some(held), Some(b)) if tcx.dyn_of(held).is_none() && self.can(held, b) => {
                        Ok(*ty)
                    }
                    _ => Err(format!(
                        "`{}` becomes a `{}`",
                        self.ty_name(from),
                        self.ty_name(*ty)
                    )),
                }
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
                // After a left operand of type `!`, the rest never runs,
                // whether or not the right one has the operator.
                let never = ta == Ty::NEVER;
                let ta = if never { tb } else { ta };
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
                if !applies && !never {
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

    /// A call of the operation `op` on `ty`: references to its operands, and
    /// a destination for the result (see `TyCtx::op_sig`).
    fn op_call(&self, op: Op, ty: Ty, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        self.only_own_params(ty)?;
        let tcx = &self.m.tcx;
        if op == Op::Drop || !self.can(ty, op.bound()) {
            return Err("isn't there".into());
        }
        let (count, ret_ok) = match op {
            Op::Clone => (1, dest_ty == ty),
            Op::Eq => (2, dest_ty == Ty::BOOL),
            Op::Ord => (2, tcx.is_ordering(dest_ty)),
            Op::Hash => (1, dest_ty == Ty::U64),
            Op::Display => (1, dest_ty == Ty::STRING),
            Op::Drop => (1, dest_ty == Ty::UNIT),
        };
        if !ret_ok {
            return Err(format!("result stored in a `{}`", self.ty_name(dest_ty)));
        }
        if args.len() != count {
            return Err(format!("{} argument(s)", args.len()));
        }
        for a in args {
            let found = self.operand_ty(a)?;
            // A `!` argument is never passed.
            if found != Ty::NEVER && tcx.pointee(found) != Some((ty, false)) {
                return Err(format!("argument of type `{}`", self.ty_name(found)));
            }
        }
        Ok(())
    }

    /// The arguments of `print` or `format`: one for each placeholder of
    /// `pieces`, of a type that it can print.
    fn format_args(&self, pieces: &[FmtPiece], args: &[Operand]) -> Result<(), String> {
        let placeholders: Vec<bool> = pieces
            .iter()
            .filter_map(|p| match p {
                FmtPiece::Lit(_) => None,
                FmtPiece::Arg { debug } => Some(*debug),
            })
            .collect();
        if placeholders.len() != args.len() {
            return Err("print argument count does not match format".into());
        }
        for (debug, a) in placeholders.into_iter().zip(args) {
            let ty = self.operand_ty(a)?;
            if !debug && !self.can(self.m.tcx.auto_deref(ty), Bound::Display) {
                return Err(format!("`{{}}` of a `{}`", self.ty_name(ty)));
            }
        }
        Ok(())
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
        let int = |ty: Ty| ty == Ty::I64 || ty == Ty::NEVER;
        // A `!` argument (`s.push_str(&(return))`) is never passed.
        let args_ok = match (m, tys.as_slice()) {
            (StringMethod::Push, [r, c]) => {
                ref_to_string(*r, receiver_mut) && (*c == Ty::CHAR || *c == Ty::NEVER)
            }
            (StringMethod::PushStr, [r, s]) => {
                ref_to_string(*r, receiver_mut) && (ref_to_string(*s, false) || *s == Ty::NEVER)
            }
            (StringMethod::Push | StringMethod::PushStr, _) => false,
            (StringMethod::Find, [r, p]) => {
                ref_to_string(*r, false) && (ref_to_string(*p, false) || *p == Ty::NEVER)
            }
            (StringMethod::FindFrom, [r, p, i]) => {
                ref_to_string(*r, false)
                    && (ref_to_string(*p, false) || *p == Ty::NEVER)
                    && int(*i)
            }
            (StringMethod::Substring, [r, lo, hi]) => ref_to_string(*r, false) && int(*lo) && int(*hi),
            (StringMethod::FindWhitespaceFrom | StringMethod::IsCharBoundary, [r, i]) => {
                ref_to_string(*r, false) && int(*i)
            }
            (
                StringMethod::Find
                | StringMethod::FindFrom
                | StringMethod::Substring
                | StringMethod::FindWhitespaceFrom
                | StringMethod::IsCharBoundary,
                _,
            ) => false,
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
            StringMethod::Substring => dest_ty == Ty::STRING,
            StringMethod::Find | StringMethod::FindFrom | StringMethod::FindWhitespaceFrom => {
                tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Option)
                    && tcx.builtin_payload(dest_ty, BuiltinEnum::SOME) == Some(Ty::I64)
            }
            StringMethod::IsCharBoundary => dest_ty == Ty::BOOL,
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
            VecMethod::Clear | VecMethod::Reverse => (vec![], Ty::UNIT),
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
            && tys[1..].iter().zip(&params).all(|(t, p)| self.fits(*t, *p));
        if !args_ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!(
                "call to `{name}` with arguments ({})",
                tys.join(", ")
            ));
        }
        if !self.fits(ret, dest_ty) && dest_ty != Ty::NEVER {
            return Err(format!(
                "call to `{name}` returns into a `{}`",
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    /// A call of the `Vec` method `m` with a function.
    /// `select`: `&Receiver[T]`s, then a `&mut Option[T]` for each, into
    /// an `int`.
    fn select_call(&self, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let (handles, outs) = tys.split_at(tys.len() / 2);
        let ok = tys.len() % 2 == 0
            && dest_ty == Ty::I64
            && handles.iter().zip(outs).all(|(&h, &o)| {
                let elem = match tcx.pointee(h) {
                    Some((h, false)) => match tcx.chan_of(h) {
                        Some((ChanEnd::Receiver, t)) => Some(t),
                        _ => None,
                    },
                    _ => None,
                };
                let out = match tcx.pointee(o) {
                    Some((o, true)) => tcx.builtin_payload(o, BuiltinEnum::SOME),
                    _ => None,
                };
                elem.is_some() && elem == out
            });
        if !ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!("`select` with arguments ({})", tys.join(", ")));
        }
        Ok(())
    }

    /// `Mutex.new(v: T) -> Mutex[T]`, `Mutex.into_inner(m: Mutex[T]) -> T`,
    /// `lock(m: &Mutex[T]) -> &mut T` or `unlock(m: &Mutex[T])`.
    fn mutex_call(&self, op: MutexOp, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let borrowed = |ty: Ty| match tcx.pointee(ty) {
            Some((m, false)) => tcx.mutex_inner(m),
            _ => None,
        };
        let ok = match (op, &tys[..]) {
            (MutexOp::New, &[v]) => tcx.mutex_inner(dest_ty) == Some(v),
            (MutexOp::IntoInner, &[m]) => tcx.mutex_inner(m) == Some(dest_ty),
            (MutexOp::Lock, &[m]) => {
                borrowed(m).is_some() && tcx.pointee(dest_ty) == borrowed(m).map(|t| (t, true))
            }
            (MutexOp::Unlock, &[m]) => borrowed(m).is_some() && dest_ty == Ty::UNIT,
            _ => false,
        };
        if !ok {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            return Err(format!(
                "call to `Mutex.{}` with arguments ({}) into a `{}`",
                op.name(),
                tys.join(", "),
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    fn vec_fn_call(&self, m: VecFn, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let name = format!("Vec.{}", m.name());
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        let bad_args = || {
            let tys: Vec<String> = tys.iter().map(|t| self.ty_name(*t)).collect();
            format!("call to `{name}` with arguments ({})", tys.join(", "))
        };
        let &[recv, f] = &tys[..] else {
            return Err(bad_args());
        };
        let vec_ty = match (m.receiver(), tcx.pointee(recv)) {
            (ReceiverKind::Value, None) => recv,
            (ReceiverKind::Ref, Some((ty, false))) => ty,
            (ReceiverKind::RefMut, Some((ty, true))) => ty,
            _ => return Err(bad_args()),
        };
        let (Some(elem), Some(f)) = (tcx.vec_elem(vec_ty), tcx.fn_ty(f)) else {
            return Err(bad_args());
        };
        let is_elem =
            |ty: Ty| (ty == elem && tcx.is_copy(ty)) || tcx.pointee(ty) == Some((elem, false));
        let takes_elems =
            f.params.len() == m.arity() && f.params.iter().all(|&p| p == f.params[0] && is_elem(p));
        let returns = m == VecFn::Map || f.ret == Ty::BOOL;
        if !f.borrowed || !takes_elems || !returns {
            return Err(bad_args());
        }
        let dest_ok = match m {
            VecFn::Map => tcx.vec_elem(dest_ty) == Some(f.ret),
            VecFn::Filter => dest_ty == vec_ty,
            VecFn::Retain | VecFn::SortBy => dest_ty == Ty::UNIT,
        };
        if !dest_ok {
            return Err(format!(
                "call to `{name}` returns into a `{}`",
                self.ty_name(dest_ty)
            ));
        }
        Ok(())
    }

    /// The function `func` as a value of type `ty`, with an environment of
    /// type `env` for a closure that has one. The body of such a closure
    /// takes a reference to it first, and nothing else can call that.
    fn fn_value(&self, func: usize, args: &[Ty], ty: Ty, env: Option<Ty>) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let Some(g) = self.m.fns.get(func) else {
            return Err(format!("value of missing function #{func}"));
        };
        self.type_args(g, args)?;
        let Some(f) = tcx.fn_ty(ty) else {
            return Err(format!("`{}` as a `{}`", g.name, self.ty_name(ty)));
        };
        let mut params = g.locals[1..=g.param_count].iter();
        let env_param = params
            .as_slice()
            .first()
            .filter(|_| g.takes_env(tcx))
            .map(|l| self.subst(l.ty, g, args));
        if env_param.is_some() {
            params.next();
        }
        let env_fits = match (env, env_param) {
            (None, None) => true,
            (Some(env), Some(param)) => {
                let (inner, mutable) = tcx.pointee(param).expect("a reference");
                let fits = if f.borrowed {
                    env == param
                } else {
                    env == inner
                };
                fits && (f.mutable || !mutable)
            }
            (Some(_), None) | (None, Some(_)) => false,
        };
        if !env_fits {
            let name = |ty: Option<Ty>, none: &str| {
                ty.map_or(none.into(), |ty| format!("`{}`", self.ty_name(ty)))
            };
            return Err(format!(
                "`{}` as a `{}` with {} environment, but it takes {}",
                g.name,
                self.ty_name(ty),
                name(env, "no"),
                name(env_param, "none")
            ));
        }
        let fits = f.params.len() == params.len()
            && f.params
                .iter()
                .zip(params)
                .all(|(p, l)| *p == self.subst(l.ty, g, args))
            && f.ret == self.subst(g.ret_ty, g, args);
        if !fits {
            return Err(format!(
                "`{}` as a `{}`, which has another signature",
                g.name,
                self.ty_name(ty)
            ));
        }
        Ok(())
    }

    /// The destination of a call that returns a `ret`.
    fn expect_dest(&self, dest_ty: Ty, ret: Ty) -> Result<(), String> {
        if dest_ty == Ty::NEVER
            || ret == Ty::NEVER
            || dest_ty == ret
            || self.m.tcx.same_fn(ret, dest_ty)
        {
            Ok(())
        } else {
            self.expect_ty("call destination", dest_ty, ret)
        }
    }

    /// `go`: a call of `go` with `args`, which all move, into a task.
    fn go_call(&self, go: &GoFn, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let (params, ret, name) = match go {
            GoFn::Fn(i, type_args) => {
                let Some(g) = self.m.fns.get(*i) else {
                    return Err(format!("`go` of missing function #{i}"));
                };
                self.type_args(g, type_args)?;
                let params = (1..=g.param_count)
                    .map(|k| self.subst(g.locals[k].ty, g, type_args))
                    .collect::<Vec<Ty>>();
                (params, self.subst(g.ret_ty, g, type_args), g.name.clone())
            }
            GoFn::Value => {
                let Some(first) = args.first() else {
                    return Err("`go` of a function value without it".into());
                };
                let ty = self.operand_ty(first)?;
                match self.m.tcx.fn_ty(ty) {
                    Some(f) if !f.borrowed => {
                        let mut params = vec![ty];
                        params.extend(f.params);
                        (params, f.ret, "a function value".to_string())
                    }
                    _ => {
                        return Err(format!("`go` of a `{}`", self.ty_name(ty)));
                    }
                }
            }
        };
        if args.len() != params.len() {
            return Err(format!(
                "`go` of `{name}` passes {} argument(s), expected {}",
                args.len(),
                params.len()
            ));
        }
        for (k, (a, &param)) in args.iter().zip(&params).enumerate() {
            let what = format!("argument {k} to `go` of `{name}`");
            self.expect_ty(&what, self.operand_ty(a)?, param)?;
            if self.m.tcx.contains_ref(param) {
                return Err(format!("{what} borrows"));
            }
        }
        match self.m.tcx.task_result(dest_ty) {
            Some(result) if result == ret || self.m.tcx.same_fn(ret, result) => Ok(()),
            _ if dest_ty == Ty::NEVER => Ok(()),
            _ => Err(format!(
                "`go` of `{name}` returns into a `{}`",
                self.ty_name(dest_ty)
            )),
        }
    }

    /// A call of the function value at `callee`.
    fn value_call(&self, callee: &Place, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let ty = self.place_ty(callee)?;
        let name = crate::pretty::place(callee);
        let Some(f) = self.m.tcx.fn_ty(ty) else {
            return Err(format!(
                "call of `{name}`, which is a `{}`",
                self.ty_name(ty)
            ));
        };
        if args.len() != f.params.len() {
            return Err(format!(
                "call of `{name}` passes {} argument(s), expected {}",
                args.len(),
                f.params.len()
            ));
        }
        for (k, (a, &param)) in args.iter().zip(&f.params).enumerate() {
            let what = format!("argument {k} to `{name}`");
            self.expect_ty(&what, self.operand_ty(a)?, param)?;
        }
        self.expect_dest(dest_ty, f.ret)
    }

    /// `chan[T](capacity)`, `tx.send(v)` or `rx.recv()`: its arguments,
    /// and a destination for what it returns.
    fn chan_call(&self, callee: &Callee, args: &[Operand], dest_ty: Ty) -> Result<(), String> {
        let tcx = &self.m.tcx;
        let tys = args
            .iter()
            .map(|a| self.operand_ty(a))
            .collect::<Result<Vec<Ty>, String>>()?;
        // The end and the values of the handle that `ty` borrows.
        let handle = |ty: Ty| match tcx.pointee(ty) {
            Some((h, false)) => tcx.chan_of(h),
            _ => None,
        };
        let (name, args_ok, dest_ok) = match (callee, tys.as_slice()) {
            (Callee::ChanNew, &[cap]) => {
                let ends = match tcx.kind(dest_ty) {
                    TyKind::Tuple(elems) => match elems[..] {
                        [tx, rx] => tcx.chan_of(tx).zip(tcx.chan_of(rx)),
                        _ => None,
                    },
                    _ => None,
                };
                let dest_ok = matches!(
                    ends,
                    Some(((ChanEnd::Sender, a), (ChanEnd::Receiver, b))) if a == b
                );
                ("chan", cap == Ty::I64, dest_ok)
            }
            (Callee::Chan(ChanMethod::Send, _), &[h, v]) => match handle(h) {
                Some((ChanEnd::Sender, t)) => (
                    "Sender.send",
                    v == t,
                    tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Result)
                        && tcx.builtin_payload(dest_ty, BuiltinEnum::OK) == Some(Ty::UNIT)
                        && tcx.builtin_payload(dest_ty, BuiltinEnum::ERR) == Some(t),
                ),
                _ => ("Sender.send", false, true),
            },
            (Callee::Chan(ChanMethod::Recv, _), &[h]) => match handle(h) {
                Some((ChanEnd::Receiver, t)) => (
                    "Receiver.recv",
                    true,
                    tcx.builtin_enum_of(dest_ty) == Some(BuiltinEnum::Option)
                        && tcx.builtin_payload(dest_ty, BuiltinEnum::SOME) == Some(t),
                ),
                _ => ("Receiver.recv", false, true),
            },
            _ => ("a channel function", false, true),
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
            (RcFn::New, &[t]) => (
                true,
                tcx.rc_inner(dest_ty)
                    .is_some_and(|c| c == t || tcx.same_fn(t, c)),
            ),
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
                        if g.takes_env(&self.m.tcx) {
                            return Err(format!(
                                "call to `{}`, a closure, without its value",
                                g.name
                            ));
                        }
                        for (k, a) in args.iter().enumerate() {
                            let what = format!("argument {k} to `{}`", g.name);
                            let param_ty = self.subst(g.locals[k + 1].ty, g, type_args);
                            self.expect_ty(&what, self.operand_ty(a)?, param_ty)?;
                        }
                        let ret_ty = self.subst(g.ret_ty, g, type_args);
                        // A function that returns `!` ends the path.
                        match (target, ret_ty == Ty::NEVER) {
                            (None, false) => {
                                Err(format!("call to `{}` has no return block", g.name))
                            }
                            (Some(_), true) => Err(format!(
                                "call to `{}`, which never returns, has a return block",
                                g.name
                            )),
                            _ => self.expect_dest(dest_ty, ret_ty),
                        }
                    }
                    Callee::Dyn(t, n) => {
                        let name = format!("`dyn {}` method {n}", self.m.tcx.trait_def(*t).name);
                        let sigs = self.m.dyn_sigs.get(t).and_then(|sigs| sigs.get(*n));
                        let Some(sig) = sigs else {
                            return Err(format!("{name} isn't in the table"));
                        };
                        let Some((receiver, args)) = args.split_first() else {
                            return Err(format!("{name} without a receiver"));
                        };
                        let of = self.m.tcx.pointee(self.operand_ty(receiver)?);
                        let of = of.map(|(d, mutable)| (self.m.tcx.dyn_of(d), mutable));
                        if of != Some((Some(Bound::User(*t)), sig.mutable)) {
                            return Err(format!("{name} on another type"));
                        }
                        if args.len() != sig.params.len() || target.is_none() {
                            return Err(format!("a wrong call of {name}"));
                        }
                        for (a, &param) in args.iter().zip(&sig.params) {
                            self.expect_ty(&name, self.operand_ty(a)?, param)?;
                        }
                        self.expect_dest(dest_ty, sig.ret)
                    }
                    Callee::Value(place) => {
                        let never = self
                            .m
                            .tcx
                            .fn_ty(self.place_ty(place)?)
                            .is_some_and(|f| f.ret == Ty::NEVER);
                        match (target, never) {
                            (None, false) => {
                                return Err("call of a function value has no return block".into());
                            }
                            (Some(_), true) => {
                                return Err("call of a function value that never returns has a return block".into());
                            }
                            _ => {}
                        }
                        self.value_call(place, args, dest_ty)
                    }
                    Callee::Op(op, ty) => {
                        let name = format!("{op:?}");
                        if target.is_none() {
                            return Err(format!("call to `{name}` has no return block"));
                        }
                        self.op_call(*op, *ty, args, dest_ty)
                            .map_err(|e| format!("`{name}` on `{}`: {e}", self.ty_name(*ty)))
                    }
                    Callee::Print { pieces, .. } => {
                        if target.is_none() {
                            return Err("print call has no return block".into());
                        }
                        self.format_args(pieces, args)
                    }
                    Callee::Format { pieces } => {
                        if target.is_none() {
                            return Err("call to `format` has no return block".into());
                        }
                        self.expect_ty("call destination", dest_ty, Ty::STRING)?;
                        self.format_args(pieces, args)
                    }
                    Callee::Panic { message } => {
                        if target.is_some() {
                            return Err("panic call must not return".into());
                        }
                        match message {
                            PanicMessage::Format(pieces) => self.format_args(pieces, args),
                            PanicMessage::Assert(_) => self.format_args(&[], args),
                        }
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
                            self.expect_dest(dest_ty, value_ty)?;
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
                    Callee::VecFn(vm) => {
                        if target.is_none() {
                            return Err(format!("call to `Vec.{}` has no return block", vm.name()));
                        }
                        self.vec_fn_call(*vm, args, dest_ty)
                    }
                    Callee::Rc(f) => {
                        if target.is_none() {
                            return Err(format!("call to `Rc.{}` has no return block", f.name()));
                        }
                        self.rc_call(*f, args, dest_ty)
                    }
                    Callee::ChanNew | Callee::Chan(..) => {
                        if target.is_none() {
                            return Err("call to a channel function has no return block".into());
                        }
                        self.chan_call(callee, args, dest_ty)
                    }
                    Callee::Select { .. } => {
                        if target.is_none() {
                            return Err("`select` has no return block".into());
                        }
                        self.select_call(args, dest_ty)
                    }
                    Callee::Mutex(f, _) => {
                        if target.is_none() {
                            return Err(format!(
                                "call to `Mutex.{}` has no return block",
                                f.name()
                            ));
                        }
                        self.mutex_call(*f, args, dest_ty)
                    }
                    Callee::ReadLine | Callee::ReadFile => {
                        if target.is_none() {
                            return Err("call to an I/O function has no return block".into());
                        }
                        self.io_call(callee, args, dest_ty)
                    }
                    Callee::Go(go) => {
                        if target.is_none() {
                            return Err("`go` has no return block".into());
                        }
                        self.go_call(go, args, dest_ty)
                    }
                    Callee::TaskJoin => {
                        if target.is_none() {
                            return Err("call to `Task.join` has no return block".into());
                        }
                        let [t] = args.as_slice() else {
                            return Err("`Task.join` takes 1 argument".into());
                        };
                        let Some(result) = self.m.tcx.task_result(self.operand_ty(t)?) else {
                            return Err("`Task.join` of a value that isn't a task".into());
                        };
                        self.expect_dest(dest_ty, result)
                    }
                    Callee::Time(f) => {
                        if target.is_none() {
                            return Err(format!(
                                "call to `std.time.{}` has no return block",
                                f.name()
                            ));
                        }
                        let (params, ret) = f.sig(&self.m.tcx);
                        if args.len() != params.len() {
                            return Err(format!("a wrong call of `std.time.{}`", f.name()));
                        }
                        for (a, &p) in args.iter().zip(params) {
                            self.expect_ty("argument", self.operand_ty(a)?, p)?;
                        }
                        self.expect_dest(dest_ty, ret)
                    }
                    Callee::Process(f) => {
                        let (params, ret) = f.sig(&self.m.tcx);
                        if target.is_none() != (ret == Ty::NEVER) {
                            return Err(format!(
                                "call to `std.process.{}` with a wrong return block",
                                f.name()
                            ));
                        }
                        if args.len() != params.len() {
                            return Err(format!("a wrong call of `std.process.{}`", f.name()));
                        }
                        for (a, &p) in args.iter().zip(params) {
                            self.expect_ty("argument", self.operand_ty(a)?, p)?;
                        }
                        self.expect_dest(dest_ty, ret)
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
            main: Some(0),
            tests: vec![],
            tcx: TyCtx::new(),
            ops: Default::default(),
            dyn_fns: Default::default(),
            dyn_sigs: Default::default(),
        }
    }

    fn unit_fn(stmts: Vec<Statement>, term: Terminator) -> FirFn {
        FirFn {
            name: "main".into(),
            symbol: "f_main".into(),
            package: PackageId::ROOT,
            span: Span::default(),
            generics: vec![],
            trait_method: None,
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

    /// `main` with the locals `_2: fn(i64) -> i64`, `_3: mut fn(i64) -> i64`,
    /// `_4: &fn(i64) -> i64` and `_5: &mut fn(i64) -> i64`, and a function
    /// `double(i64) -> i64` with index 1.
    fn functions() -> (FirModule, [Ty; 4]) {
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let sig = vec![Ty::I64, Ty::I64];
        let tys = [
            TyKind::Fn {
                mutable: false,
                sig: sig.clone(),
            },
            TyKind::Fn {
                mutable: true,
                sig: sig.clone(),
            },
            TyKind::FnRef {
                mutable: false,
                sig: sig.clone(),
            },
            TyKind::FnRef { mutable: true, sig },
        ]
        .map(|k| m.tcx.intern(k));
        for ty in tys {
            m.fns[0].locals.push(LocalDecl { ty, name: None });
        }
        let mut double = unit_fn(vec![], Terminator::Return);
        double.name = "double".into();
        double.ret_ty = Ty::I64;
        double.param_count = 1;
        double.locals[0].ty = Ty::I64;
        m.fns.push(double);
        (m, tys)
    }

    #[test]
    fn checks_function_values() {
        let (mut m, [f, mf, rf, rmf]) = functions();
        let l = |i| Place::local(Local(i));
        let value = |ty| Rvalue::FnValue {
            func: 1,
            args: vec![],
            ty,
        };
        // A named function can be of every kind, and a `fn` is a `mut fn`,
        // borrowed or not.
        m.fns[0].blocks[0].stmts = vec![
            assign(2, value(f)),
            assign(3, value(mf)),
            assign(4, value(rf)),
            assign(5, value(rmf)),
            assign(4, Rvalue::FnRef(false, l(2))),
            assign(5, Rvalue::FnRef(true, l(2))),
            assign(5, Rvalue::FnRef(true, l(3))),
            assign(5, Rvalue::Use(Operand::Copy(l(4)))),
            assign(3, Rvalue::Use(Operand::Move(l(2)))),
        ];
        assert_eq!(validate(&m), Ok(()));
        let mut error = |s: Statement| {
            m.fns[0].blocks[0].stmts = vec![s];
            let e = validate(&m).unwrap_err();
            e.strip_prefix("invalid FIR in `main`: bb0: ")
                .unwrap()
                .to_string()
        };
        assert_eq!(
            error(assign(4, Rvalue::FnRef(false, l(3)))),
            "`&fn` of a `mut fn(i64) -> i64`"
        );
        assert_eq!(
            error(assign(5, Rvalue::FnRef(true, l(4)))),
            "`&mut fn` of a `&fn(i64) -> i64`"
        );
        assert_eq!(
            error(assign(2, Rvalue::Use(Operand::Move(l(3))))),
            "assigned value has type `mut fn(i64) -> i64`, expected `fn(i64) -> i64`"
        );
        assert_eq!(
            error(assign(4, Rvalue::Use(Operand::Copy(l(5))))),
            "assigned value has type `&mut fn(i64) -> i64`, expected `&fn(i64) -> i64`"
        );
        // A borrowed function doesn't become an owned one.
        assert_eq!(
            error(assign(2, Rvalue::Use(Operand::Copy(l(4))))),
            "assigned value has type `&fn(i64) -> i64`, expected `fn(i64) -> i64`"
        );
        assert_eq!(error(assign(1, value(Ty::I64))), "`double` as a `i64`");
        let main = Rvalue::FnValue {
            func: 0,
            args: vec![],
            ty: f,
        };
        assert_eq!(
            error(assign(2, main)),
            "`main` as a `fn(i64) -> i64`, which has another signature"
        );
        assert_eq!(
            error(assign(1, Rvalue::Clone(l(2)))),
            "clone of a `fn(i64) -> i64`"
        );
    }

    #[test]
    fn checks_closures() {
        // `main` with the environment `_6` and the references `_7` and `_8`
        // to it, `reads(&env, i64) -> i64` with index 2 and `changes(&mut
        // env, i64) -> i64` with index 3.
        let (mut m, [f, mf, rf, rmf]) = functions();
        let env = m.tcx.intern(TyKind::Env(vec![Ty::STRING]));
        let shared = m.tcx.intern(TyKind::Ref(false, env));
        let unshared = m.tcx.intern(TyKind::Ref(true, env));
        for ty in [env, shared, unshared] {
            m.fns[0].locals.push(LocalDecl { ty, name: None });
        }
        for (name, ty) in [("reads", shared), ("changes", unshared)] {
            let mut g = m.fns[1].clone();
            g.name = name.into();
            g.param_count = 2;
            g.locals.insert(1, LocalDecl { ty, name: None });
            m.fns.push(g);
        }
        let l = |i| Place::local(Local(i));
        let value = |func, env: Operand, ty| Rvalue::Closure {
            func,
            args: vec![],
            env,
            ty,
        };
        let mut check = |s: Statement| {
            m.fns[0].blocks[0].stmts = vec![s];
            let e = validate(&m).map_err(|e| {
                e.strip_prefix("invalid FIR in `main`: bb0: ")
                    .unwrap()
                    .to_string()
            });
            e.err().unwrap_or_default()
        };
        // An owned closure takes the environment, a borrowed one a
        // reference to it.
        for (func, env, to, ty) in [
            (2, Operand::Move(l(6)), 2, f),
            (2, Operand::Move(l(6)), 3, mf),
            (3, Operand::Move(l(6)), 3, mf),
            (2, Operand::Copy(l(7)), 4, rf),
            (2, Operand::Copy(l(7)), 5, rmf),
            (3, Operand::Copy(l(8)), 5, rmf),
        ] {
            assert_eq!(check(assign(to, value(func, env, ty))), "");
        }
        // One that changes what it captured is no `fn`.
        assert_eq!(
            check(assign(2, value(3, Operand::Move(l(6)), f))),
            "`changes` as a `fn(i64) -> i64` with `captures(String)` environment, but it takes `&mut captures(String)`"
        );
        assert_eq!(
            check(assign(4, value(2, Operand::Move(l(6)), rf))),
            "`reads` as a `&fn(i64) -> i64` with `captures(String)` environment, but it takes `&captures(String)`"
        );
        assert_eq!(
            check(assign(2, value(1, Operand::Move(l(6)), f))),
            "`double` as a `fn(i64) -> i64` with `captures(String)` environment, but it takes none"
        );
        let no_env = Rvalue::FnValue {
            func: 2,
            args: vec![],
            ty: f,
        };
        assert_eq!(
            check(assign(2, no_env)),
            "`reads` as a `fn(i64) -> i64` with no environment, but it takes `&captures(String)`"
        );
    }

    #[test]
    fn checks_calls_of_function_values() {
        let (mut m, _) = functions();
        let done = m.fns[0].blocks[0].clone();
        m.fns[0].blocks.push(done);
        let one = Operand::Const(Const::Int(1), Ty::I64);
        let mut call = |callee: u32, args: &[Operand], dest: u32, target: Option<u32>| {
            m.fns[0].blocks[0].term = Terminator::Call {
                callee: Callee::Value(Place::local(Local(callee))),
                args: args.to_vec(),
                dest: Place::local(Local(dest)),
                target: target.map(BlockId),
                span: Span::new(0, 0),
            };
            validate(&m)
        };
        for callee in 2..=5 {
            assert_eq!(call(callee, std::slice::from_ref(&one), 1, Some(1)), Ok(()));
        }
        let error = |r: Result<(), String>| {
            let e = r.unwrap_err();
            e.strip_prefix("invalid FIR in `main`: bb0: ")
                .unwrap()
                .to_string()
        };
        assert_eq!(
            error(call(1, std::slice::from_ref(&one), 1, Some(1))),
            "call of `_1`, which is a `i64`"
        );
        assert_eq!(
            error(call(2, &[], 1, Some(1))),
            "call of `_2` passes 0 argument(s), expected 1"
        );
        assert_eq!(
            error(call(2, &[Operand::bool(true)], 1, Some(1))),
            "argument 0 to `_2` has type `bool`, expected `i64`"
        );
        assert_eq!(
            error(call(2, std::slice::from_ref(&one), 0, Some(1))),
            "call destination has type `()`, expected `i64`"
        );
        assert_eq!(
            error(call(2, &[one], 1, None)),
            "call of a function value has no return block"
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
            assign(4, Rvalue::Binary(BinOp::Lt, s(), s())),
            assign(2, Rvalue::Binary(BinOp::Add, s(), s())),
        ];
        assert_eq!(with(&m, ok, None), Ok(()));
        let minus = vec![assign(2, Rvalue::Binary(BinOp::Sub, s(), s()))];
        assert_eq!(
            with(&m, minus, None),
            Err("invalid FIR in `main`: bb0: `-` on `String`".into())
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
    fn checks_vector_methods_with_functions() {
        // `_1: Vec[i64]`, `_2: &mut Vec[i64]`, `_3: bool`, and functions:
        // `_4: &fn(i64) -> bool`, `_5: &mut fn(i64, i64) -> bool`,
        // `_6: &fn(&bool) -> bool`, `_7: fn(i64) -> bool`.
        let mut m = module(unit_fn(vec![], Terminator::Return));
        let vec_ty = m.tcx.intern(TyKind::Vec(Ty::I64));
        let mut_ref = m.tcx.intern(TyKind::Ref(true, vec_ty));
        let bool_ref = m.tcx.intern(TyKind::Ref(false, Ty::BOOL));
        let mut func = |mutable, borrowed, params: &[Ty]| {
            m.tcx.intern_fn(ferro_sema::FnTy {
                mutable,
                borrowed,
                params: params.to_vec(),
                ret: Ty::BOOL,
            })
        };
        let fns = [
            func(false, true, &[Ty::I64]),
            func(true, true, &[Ty::I64, Ty::I64]),
            func(false, true, &[bool_ref]),
            func(false, false, &[Ty::I64]),
        ];
        let f = &mut m.fns[0];
        f.locals.truncate(1);
        for ty in [vec_ty, mut_ref, Ty::BOOL].into_iter().chain(fns) {
            f.locals.push(LocalDecl { ty, name: None });
        }
        f.blocks.push(BasicBlock {
            stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
            term: Terminator::Return,
        });
        let with = |method: VecFn, recv: u32, func: u32, dest: u32| {
            let mut m = m.clone();
            m.fns[0].blocks[0] = BasicBlock {
                stmts: vec![],
                term: Terminator::Call {
                    callee: Callee::VecFn(method),
                    args: [recv, func]
                        .map(|l| Operand::Copy(Place::local(Local(l))))
                        .into(),
                    dest: Place::local(Local(dest)),
                    target: Some(BlockId(1)),
                    span: Span::new(0, 0),
                },
            };
            validate(&m).map_err(|e| e.replace("invalid FIR in `main`: bb0: call to ", ""))
        };
        assert_eq!(with(VecFn::Retain, 2, 4, 0), Ok(()));
        assert_eq!(with(VecFn::SortBy, 2, 5, 0), Ok(()));
        let bad = |method: &str, args: &str| Err(format!("`Vec.{method}` with arguments ({args})"));
        let retain = with(VecFn::Retain, 1, 4, 0);
        assert_eq!(retain, bad("retain", "Vec[i64], &fn(i64) -> bool"));
        // Other elements, another number of them, and an owned function.
        let retain = with(VecFn::Retain, 2, 6, 0);
        assert_eq!(retain, bad("retain", "&mut Vec[i64], &fn(&bool) -> bool"));
        let retain = with(VecFn::Retain, 2, 5, 0);
        assert_eq!(
            retain,
            bad("retain", "&mut Vec[i64], &mut fn(i64, i64) -> bool")
        );
        let retain = with(VecFn::Retain, 2, 7, 0);
        assert_eq!(retain, bad("retain", "&mut Vec[i64], fn(i64) -> bool"));
        let retain = with(VecFn::Retain, 2, 4, 3);
        assert_eq!(retain, Err("`Vec.retain` returns into a `bool`".into()));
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
        // A struct without an impl.
        let lone = m.tcx.add_adt(AdtDef {
            name: "Lone".into(),
            span: Span::default(),
            home: None,
            kind: ferro_sema::AdtKind::Struct(vec![]),
            builtin: None,
            generic: None,
        });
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
                vec![m.tcx.option(lone)],
                "bb0: type argument `Option[Lone]` of `f` doesn't satisfy `Eq`",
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
