//! Expression checking. Every expression is checked with an optional
//! *expected type* from its context (`expr_with`); number literals take their
//! type from it, and it flows into block tails, branches and `break` values.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::LocalId;
use crate::check::{Checker, LoopCx, LoopKind, count};
use crate::format::parse_format;
use crate::generics::TypeRef;
use crate::infer::Site;
use crate::packages::PathKind;
use crate::trait_call::CallSite;
use crate::{
    AdtKind, Bound, Builtin, BuiltinEnum, Coercion, FmtPiece, FnId, FnTy, MethodRes, Res,
    StringMethod, TemplateId, Ty, TyKind, VecFn, VecMethod,
};

/// See `Checker::place_mutability`.
pub(crate) enum PlaceMut {
    NotPlace,
    /// The place is (part of) this local.
    Local(LocalId),
    /// The place is reached through a reference of this mutability.
    BehindRef(bool),
}

impl Checker<'_> {
    /// How to make immutable local `l` mutable. The parameters of a
    /// function and `self` can't be declared with `var`, so they have to be
    /// copied into one.
    pub(crate) fn immutable_hint(&self, l: LocalId) -> String {
        let name = self.name(self.t.local(l).name).to_string();
        if self.closure_params.contains(&l) && !name.contains(' ') {
            return format!("declare the parameter as `var {name}` to make it mutable");
        }
        match (self.is_param(l), name.as_str()) {
            (true, "self") => {
                "`self` can't be declared with `var`; copy it into one first: `var s = self`"
                    .to_string()
            }
            (true, _) => format!(
                "a parameter can't be declared with `var`; copy it into one first: `var {name} = {name}`"
            ),
            (false, _) => "declare it with `var` to make it mutable".to_string(),
        }
    }

    /// Whether `l` is a parameter of a function or a closure.
    pub(crate) fn is_param(&self, l: LocalId) -> bool {
        self.closure_params.contains(&l) || self.t.fns.iter().any(|f| f.params.contains(&l))
    }

    /// Checks `e` with no expected type.
    pub(crate) fn expr(&mut self, e: ExprId) -> Ty {
        self.expr_with(e, None)
    }

    /// Checks `e`, then requires its type to be `expected` (E0202).
    pub(crate) fn expect(&mut self, e: ExprId, expected: Ty) -> Ty {
        let ty = self.expr_with(e, Some(expected));
        self.coerce_expr(e, ty, expected);
        ty
    }

    /// Checks `e` and records its type. `expected` is a hint only: callers
    /// that require a type use `expect`.
    pub(crate) fn expr_with(&mut self, e: ExprId, expected: Option<Ty>) -> Ty {
        // No value is a `dyn Shape` by itself.
        let expected = expected.filter(|&t| self.t.tcx.dyn_of(t).is_none());
        let ty = self.expr_inner(e, expected);
        self.t.expr_ty[e.0 as usize] = ty;
        match expected {
            Some(expected) => self.make_dyn(e, ty, expected),
            None => ty,
        }
    }

    fn expr_inner(&mut self, e: ExprId, expected: Option<Ty>) -> Ty {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(v) => self.int_literal(*v as i128, span, expected),
            ExprKind::Float(_) => match expected {
                Some(Ty::F32) => Ty::F32,
                _ => Ty::F64,
            },
            ExprKind::Char(_) => Ty::CHAR,
            ExprKind::Str(_) => Ty::STRING,
            ExprKind::Bool(_) => Ty::BOOL,
            ExprKind::Unit => Ty::UNIT,
            ExprKind::Name(sym) => self.name_expr(e, *sym, expected),
            ExprKind::Unary(op, a) => self.unary(e, *op, *a, expected),
            ExprKind::Ref(mutable, a) => self.ref_expr(*mutable, *a, expected),
            ExprKind::Deref(a) => self.deref_expr(e, *a),
            ExprKind::Binary(op, a, b) => self.binary(e, *op, *a, *b, expected),
            ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
            ExprKind::Call(callee, args) => self.call(e, *callee, args, expected),
            ExprKind::Go(inner) => self.go_expr(e, *inner, expected),
            ExprKind::MethodCall(recv, name, args) => {
                self.method_call(e, *recv, *name, args, expected)
            }
            ExprKind::Tuple(elems) => {
                let hints: Vec<Option<Ty>> = match expected.and_then(|t| self.t.tcx.tuple_elems(t))
                {
                    Some(tys) if tys.len() == elems.len() => tys.iter().map(|t| Some(*t)).collect(),
                    _ => vec![None; elems.len()],
                };
                let tys = elems
                    .iter()
                    .zip(hints)
                    .map(|(e, hint)| self.expr_with(*e, hint))
                    .collect();
                self.t.tcx.intern(TyKind::Tuple(tys))
            }
            ExprKind::Try(a) => self.try_expr(e, *a),
            ExprKind::Index(base, index) => self.index_expr(e, *base, *index, expected),
            ExprKind::VecLit(elems) => self.vec_lit(e, elems, expected),
            ExprKind::TupleField(base, index, index_span) => {
                let base_ty = self.expr(*base);
                let base_ty = self.t.tcx.auto_deref(base_ty);
                if base_ty == Ty::ERROR {
                    return Ty::ERROR;
                }
                if let Some(&ty) = self
                    .t
                    .tcx
                    .tuple_elems(base_ty)
                    .and_then(|tys| tys.get(*index as usize))
                {
                    return ty;
                }
                let msg = format!("no field `{index}` on type `{}`", self.ty_name(base_ty));
                self.err(Diagnostic::error("E0224", msg).primary(*index_span, "unknown field"));
                Ty::ERROR
            }
            ExprKind::Field(base, name) => {
                let site = CallSite {
                    e,
                    name: *name,
                    args: &[],
                    expected,
                };
                if self.package_name(*base).is_some() {
                    return self.package_value(e, *base, *name, expected);
                }
                if let Some(owner) = self.type_ref(*base) {
                    if owner == TypeRef::Ty(Ty::ERROR) && self.type_exprs.contains(base) {
                        return Ty::ERROR;
                    }
                    let ty = self.decl_ty(owner);
                    let (_, def) = self.t.tcx.adt_of(ty).unzip();
                    let variant = def.is_some_and(|def| def.variant_index(name.sym).is_some());
                    if !variant && let Some(id) = self.usable_method_of(ty, name.sym) {
                        self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                        let what = format!(
                            "function `{}.{}`",
                            self.decl_name(owner),
                            self.name(name.sym)
                        );
                        let known = match owner {
                            TypeRef::Ty(ty) => self.type_args_of(ty),
                            TypeRef::Template(_) => vec![],
                        };
                        return self.fn_value(e, id, name.span, what, known, expected);
                    }
                    if !variant {
                        if let Some(ty) = self.trait_fn_of_type(site, owner) {
                            self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                            return ty;
                        }
                        if self.is_op_of(ty, name.sym) {
                            self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                            self.op_as_value(*name, &self.decl_name(owner));
                            return Ty::ERROR;
                        }
                    }
                    if !variant && self.is_private_here(ty, *name) {
                        self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                        return Ty::ERROR;
                    }
                    if self.is_enum(ty) {
                        self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                        return self.qualified_variant(e, owner, *name, None, expected);
                    }
                    if owner != TypeRef::Ty(Ty::ERROR) {
                        self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                        return self.no_assoc_fn(owner, *name);
                    }
                }
                if let Some(ty) = self.word_type(*base)
                    && let Some(found) = self.trait_fn_of_type(site, TypeRef::Ty(ty))
                {
                    self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                    return found;
                }
                if self.builtin_method_value(*base, *name) {
                    return Ty::ERROR;
                }
                if let Some(bound) = self.trait_ref(*base) {
                    self.type_name_expr(*base);
                    if !self.check_trait_ref(*base) {
                        return Ty::ERROR;
                    }
                    return self.trait_fn_of_trait(site, bound);
                }
                if let Some(ty) = self.word_type(*base) {
                    self.t.expr_ty[base.0 as usize] = Ty::UNIT;
                    return self.no_assoc_fn(TypeRef::Ty(ty), *name);
                }
                let base_ty = self.expr(*base);
                let base_ty = self.t.tcx.auto_deref(base_ty);
                if base_ty == Ty::ERROR {
                    return Ty::ERROR;
                }
                if let Some((_, def)) = self.t.tcx.adt_of(base_ty)
                    && let Some(i) = def.field_index(name.sym)
                {
                    let field = &def.fields()[i];
                    if self.can_use_field(base_ty, field) {
                        return field.ty;
                    }
                    self.private_field(base_ty, *name);
                    return Ty::ERROR;
                }
                let msg = format!(
                    "no field `{}` on type `{}`",
                    self.name(name.sym),
                    self.ty_name(base_ty)
                );
                let d = Diagnostic::error("E0224", msg).primary(name.span, "unknown field");
                let d = self.unknown_field_hint(d, *base, base_ty, name.sym);
                let d = match expected {
                    // `each(p.area)`: the method with its `p` in it.
                    Some(t)
                        if self.t.tcx.fn_ty(t).is_some()
                            && self.usable_method_of(base_ty, name.sym).is_some() =>
                    {
                        d.hint("to pass it as a function, call it in a closure: `fn() => ...`")
                    }
                    _ => d,
                };
                self.err(d);
                Ty::ERROR
            }
            ExprKind::StructLit(name, fields) => self.struct_lit(e, *name, fields, expected),
            ExprKind::If(cond, then, els) => {
                self.expect(*cond, Ty::BOOL);
                // Without `else`, the block gives `()`.
                let then_ty = self.block(
                    then,
                    if els.is_none() {
                        Some(Ty::UNIT)
                    } else {
                        expected
                    },
                );
                self.if_else_ty(then, then_ty, *els, expected)
            }
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.if_let(*pat, *scrut, then, *els, expected)
            }
            ExprKind::WhileLet(pat, scrut, body) => self.while_let(*pat, *scrut, body),
            ExprKind::For(pat, target, body) => self.for_expr(*pat, *target, body),
            ExprKind::Match(scrut, arms) => self.match_expr(*scrut, arms, expected),
            ExprKind::Select(arms) => self.select_expr(arms, expected),
            ExprKind::While(cond, body) => {
                self.expect(*cond, Ty::BOOL);
                self.loops.push(LoopCx {
                    kind: LoopKind::While,
                    break_ty: None,
                    expected: None,
                });
                let ty = self.block(body, Some(Ty::UNIT));
                self.loops.pop();
                self.coerce(ty, Ty::UNIT, body.span);
                Ty::UNIT
            }
            ExprKind::Loop(body) => {
                self.loops.push(LoopCx {
                    kind: LoopKind::Loop,
                    break_ty: None,
                    expected,
                });
                let ty = self.block(body, Some(Ty::UNIT));
                let cx = self.loops.pop().unwrap();
                self.coerce(ty, Ty::UNIT, body.span);
                cx.break_ty.unwrap_or(Ty::NEVER)
            }
            ExprKind::Block(b) => self.block(b, expected),
            ExprKind::Break(value) => self.break_expr(span, *value),
            ExprKind::Continue => {
                if self.loops.is_empty() {
                    let d = Diagnostic::error("E0209", "`continue` outside of a loop")
                        .primary(span, "");
                    let d = self.loop_outside_note(d);
                    self.err(d);
                }
                Ty::NEVER
            }
            ExprKind::Return(value) if self.returns_open() => self.open_return(*value, span),
            ExprKind::Return(value) => {
                let ret = self.ret_ty;
                match value {
                    Some(v) => {
                        self.expect(*v, ret);
                    }
                    None => {
                        self.coerce(Ty::UNIT, ret, span);
                    }
                }
                Ty::NEVER
            }
            ExprKind::Closure(c) => self.closure(e, c, expected),
            ExprKind::TypeArgs(base, items) => {
                if let Some((name, items)) = self.bracketed(e) {
                    return self.bracketed_value(e, name, &items, expected);
                }
                self.expr(*base);
                self.check_args_only(items);
                self.err(
                    Diagnostic::error("E0219", "an index is a single value")
                        .primary(span, "`[]` takes one index"),
                );
                Ty::ERROR
            }
            ExprKind::Type(_) => {
                self.err(
                    Diagnostic::error("E0201", "a type can't be used as a value").primary(span, ""),
                );
                Ty::ERROR
            }
            ExprKind::Error => Ty::ERROR,
        }
    }

    /// The type of an `if` (or `if let`) whose then-block has type
    /// `then_ty`: both branches must agree, and without `else` the
    /// then-block must be `()`.
    pub(crate) fn if_else_ty(
        &mut self,
        then: &Block,
        then_ty: Ty,
        els: Option<ExprId>,
        expected: Option<Ty>,
    ) -> Ty {
        match els {
            Some(els) => {
                let hint = if then_ty == Ty::NEVER {
                    expected
                } else {
                    Some(then_ty)
                };
                let else_ty = self.expr_with(els, hint);
                let span = self.span(els);
                self.join(then_ty, else_ty, span)
            }
            None => {
                let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
                self.coerce(then_ty, Ty::UNIT, span);
                Ty::UNIT
            }
        }
    }

    // ----- literals ------------------------------------------------------

    /// An integer literal with value `value` (already negated for `-5`).
    /// Its type is the expected integer type, or `i64`.
    fn int_literal(&mut self, value: i128, span: Span, expected: Option<Ty>) -> Ty {
        let ty = match expected {
            Some(t) if self.t.tcx.is_int(t) => t,
            _ => Ty::I64,
        };
        let it = self.t.tcx.int_ty(ty).unwrap();
        // A negative literal of an unsigned type is reported as E0219 by
        // the caller, not as out of range.
        let negative_unsigned = !it.signed() && value < 0;
        if !negative_unsigned && (value < it.min() || value > it.max()) {
            let msg = format!("integer literal is out of range for `{}`", it.name());
            let label = format!(
                "the range of `{}` is {}..={}",
                it.name(),
                it.min(),
                it.max()
            );
            self.err(Diagnostic::error("E0205", msg).primary(span, label));
        }
        ty
    }

    /// True for literals whose type comes from context: `1`, `-1`, `1.5`.
    pub(crate) fn is_number_literal(&self, e: ExprId) -> bool {
        match &self.m.expr(e).kind {
            ExprKind::Int(_) | ExprKind::Float(_) => true,
            ExprKind::Unary(UnOp::Neg, a) => self.is_number_literal(*a),
            _ => false,
        }
    }

    // ----- operators -----------------------------------------------------

    fn op_error(&mut self, span: Span, op: &str, ty: Ty) {
        let msg = format!(
            "cannot apply operator `{op}` to type `{}`",
            self.ty_name(ty)
        );
        let d = Diagnostic::error("E0219", msg).primary(span, "");
        let bound = match op {
            "==" | "!=" => Some(Bound::Eq),
            "<" | "<=" | ">" | ">=" => Some(Bound::Ord),
            _ => None,
        };
        let d = match (self.t.tcx.kind(ty), bound) {
            (_, Some(b)) => self.without_op(d, ty, b),
            (TyKind::Param(_), None) => {
                d.note(format!("no bound allows `{op}` on a type parameter yet"))
            }
            (TyKind::Rc(_), _) => d.hint("arithmetic needs the contents of an `Rc`: write `*r`"),
            _ => d,
        };
        self.err(d);
    }

    /// `d`, about an operation that `ty` lacks because it doesn't implement
    /// `b`, with the part of the type that is to blame and what to do.
    pub(crate) fn without_op(&self, d: Diagnostic, ty: Ty, b: Bound) -> Diagnostic {
        let Err(missing) = self.t.tcx.find_impl(b, ty) else {
            return d;
        };
        let d = self.missing_note(d, ty, missing);
        self.with_bound_hint(d, ty, b)
    }

    fn unary(&mut self, e: ExprId, op: UnOp, a: ExprId, expected: Option<Ty>) -> Ty {
        let span = self.span(e);
        if op == UnOp::Neg
            && let ExprKind::Int(v) = self.m.expr(a).kind
        {
            // `-5` is one literal, so `-128` fits in `i8`.
            let ty = self.int_literal(-(v as i128), span, expected);
            self.t.expr_ty[a.0 as usize] = ty;
            if !self.t.tcx.int_ty(ty).unwrap().signed() {
                self.op_error(span, "-", ty);
            }
            return ty;
        }
        let ty = self.expr_with(a, expected);
        if matches!(ty, Ty::ERROR | Ty::NEVER) {
            return Ty::ERROR;
        }
        let ok = match (op, self.t.tcx.kind(ty)) {
            (UnOp::Neg, TyKind::Int(it)) => it.signed(),
            (UnOp::Neg, TyKind::Float(_)) => true,
            (UnOp::Not, TyKind::Int(_) | TyKind::Bool) => true,
            _ => false,
        };
        if !ok {
            self.op_error(span, op.as_str(), ty);
            return Ty::ERROR;
        }
        ty
    }

    /// E0241 for the argument `a` of `assert_eq`, whose type `ty` has no
    /// `Eq`.
    fn not_comparable(&mut self, a: ExprId, ty: Ty) {
        let msg = format!("`{}` doesn't implement `Eq`", self.ty_name(ty));
        let d = Diagnostic::error("E0241", msg)
            .primary(self.span(a), "`assert_eq` compares its arguments with `==`");
        let d = match (&self.m.expr(a).kind, self.t.tcx.pointee(ty)) {
            (ExprKind::Ref(..), Some(_)) => {
                d.hint("leave out the `&`: `assert_eq` only borrows its arguments")
            }
            (_, Some(_)) => {
                let text = self.place_text(a);
                d.hint(format!("compare what the reference points to: `*{text}`"))
            }
            _ => self.without_op(d, ty, Bound::Eq),
        };
        self.err(d);
    }

    /// Checks the two operands of a binary operator, or the arguments of
    /// `assert_eq` (then `e` is the call), that must have the same type. A
    /// number literal on the left takes its type from the right (`2 + x`).
    /// Returns the operand type, or `None` after an error.
    fn same_type_operands(
        &mut self,
        e: ExprId,
        op: BinOp,
        a: ExprId,
        b: ExprId,
        expected: Option<Ty>,
    ) -> Option<Ty> {
        let swapped = self.is_number_literal(a) && !self.is_number_literal(b);
        let (first, second) = if swapped { (b, a) } else { (a, b) };
        let ty = self.expr_with(first, expected);
        if ty == Ty::ERROR {
            self.expr(second);
            return None;
        }
        if ty == Ty::NEVER {
            let other = self.expr_with(second, expected);
            return (other != Ty::ERROR).then_some(other);
        }
        if !self.operator_applies(op, ty) {
            // For `1 + true`, blame the right operand, as if the literal
            // had been checked first.
            let lit_ty = if swapped {
                self.expr(second)
            } else {
                Ty::ERROR
            };
            if swapped && self.operator_applies(op, lit_ty) {
                let span = self.span(first);
                self.coerce(ty, lit_ty, span);
            } else {
                if let ExprKind::Call(..) = self.m.expr(e).kind {
                    self.not_comparable(first, ty);
                } else {
                    let span = self.span(e);
                    self.op_error(span, op.as_str(), ty);
                }
                if !swapped {
                    // With the left type as a hint, `o == None` reports
                    // only the operator.
                    self.expr_with(second, Some(ty));
                }
            }
            return None;
        }
        self.expect(second, ty);
        Some(ty)
    }

    pub(crate) fn operator_applies(&self, op: BinOp, ty: Ty) -> bool {
        use BinOp::*;
        let kind = self.t.tcx.kind(ty);
        match op {
            // `a + b` on strings makes a new string from both.
            Add => matches!(kind, TyKind::Int(_) | TyKind::Float(_) | TyKind::String),
            Sub | Mul | Div | Rem => matches!(kind, TyKind::Int(_) | TyKind::Float(_)),
            BitAnd | BitOr | BitXor => matches!(kind, TyKind::Int(_) | TyKind::Bool),
            Shl | Shr => matches!(kind, TyKind::Int(_)),
            Lt | Le | Gt | Ge => self.t.tcx.satisfies(ty, Bound::Ord),
            Eq | Ne => self.t.tcx.satisfies(ty, Bound::Eq),
            And | Or => matches!(kind, TyKind::Bool),
        }
    }

    fn binary(&mut self, e: ExprId, op: BinOp, a: ExprId, b: ExprId, expected: Option<Ty>) -> Ty {
        use BinOp::*;
        match op {
            And | Or => {
                self.expect(a, Ty::BOOL);
                self.expect(b, Ty::BOOL);
                Ty::BOOL
            }
            Shl | Shr => {
                // The shift amount may be any integer type.
                let ty = self.expr_with(a, expected);
                let amount = self.expr(b);
                let mut result = ty;
                if !matches!(ty, Ty::ERROR | Ty::NEVER) && !self.t.tcx.is_int(ty) {
                    let span = self.span(e);
                    self.op_error(span, op.as_str(), ty);
                    result = Ty::ERROR;
                }
                if !matches!(amount, Ty::ERROR | Ty::NEVER) && !self.t.tcx.is_int(amount) {
                    let span = self.span(b);
                    self.op_error(span, op.as_str(), amount);
                    result = Ty::ERROR;
                }
                result
            }
            Eq | Ne | Lt | Le | Gt | Ge => {
                let ty = self.same_type_operands(e, op, a, b, None);
                self.intern_operand_ref(ty);
                Ty::BOOL
            }
            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor => {
                let ty = self.same_type_operands(e, op, a, b, expected);
                self.intern_operand_ref(ty);
                ty.unwrap_or(Ty::ERROR)
            }
        }
    }

    /// Lowering borrows operands that aren't Copy (strings, and values of
    /// a type parameter) where they are, as it does `print` arguments: that
    /// needs the type `&String` or `&T`.
    fn intern_operand_ref(&mut self, operand_ty: Option<Ty>) {
        if let Some(ty) = operand_ty
            && !self.t.tcx.is_copy(ty)
        {
            self.t.tcx.intern(TyKind::Ref(false, ty));
        }
    }

    /// Whether the place expression `e` may be assigned or mutably
    /// borrowed. Places reached through references (`*r`, or a field or
    /// an element through auto-deref) are mutable only if every reference
    /// on the way is `&mut`; otherwise the root variable decides: the
    /// elements of a vector belong to it, as its fields belong to a
    /// struct.
    pub(crate) fn place_mutability(&self, e: ExprId) -> PlaceMut {
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => match self.t.res.get(&e) {
                Some(Res::Local(l)) => PlaceMut::Local(*l),
                Some(Res::Fn(_) | Res::Builtin(_)) | None => PlaceMut::NotPlace,
            },
            ExprKind::TupleField(base, _, _)
            | ExprKind::Field(base, _)
            | ExprKind::Index(base, _) => match self.t.tcx.deref_mutability(self.t.ty(*base)) {
                Some(mutable) => PlaceMut::BehindRef(mutable && !self.behind_shared(*base)),
                None => self.place_mutability(*base),
            },
            ExprKind::Deref(base) => match self.t.tcx.pointee(self.t.ty(*base)) {
                Some((_, mutable)) => PlaceMut::BehindRef(mutable && !self.behind_shared(*base)),
                // A box's contents belong to the box.
                None if self.t.tcx.box_inner(self.t.ty(*base)).is_some() => {
                    self.place_mutability(*base)
                }
                // An `Rc`'s contents may be shared.
                None if self.t.tcx.rc_inner(self.t.ty(*base)).is_some() => {
                    PlaceMut::BehindRef(false)
                }
                None => PlaceMut::NotPlace,
            },
            _ => PlaceMut::NotPlace,
        }
    }

    /// Whether the place `e` is reached through a `&` reference, so that
    /// a `&mut` stored there only allows reading: `*q` for `q: &&mut T`.
    /// A local holding a `&mut` (even one that isn't `var`) does not count.
    pub(crate) fn behind_shared(&self, e: ExprId) -> bool {
        matches!(self.place_mutability(e), PlaceMut::BehindRef(false))
    }

    /// True for the expression forms that can name a place: `x`, `x.f`,
    /// `x.0`, `*r` and `v[i]`.
    pub(crate) fn is_place_form(&self, e: ExprId) -> bool {
        matches!(
            self.m.expr(e).kind,
            ExprKind::Name(_)
                | ExprKind::Field(..)
                | ExprKind::TupleField(..)
                | ExprKind::Deref(_)
                | ExprKind::Index(..)
        )
    }

    /// A short description of a place for messages: `p`, `self.x`, `t.0`,
    /// `*r`, `v[i]`. An index that isn't a name or a number is written
    /// `_`.
    pub(crate) fn place_text(&self, e: ExprId) -> String {
        match &self.m.expr(e).kind {
            ExprKind::Name(sym) => self.name(*sym).to_string(),
            ExprKind::Field(base, name) => {
                format!("{}.{}", self.base_text(*base), self.name(name.sym))
            }
            ExprKind::TupleField(base, i, _) => format!("{}.{i}", self.base_text(*base)),
            ExprKind::Deref(base) => format!("*{}", self.place_text(*base)),
            ExprKind::Index(base, index) => {
                format!("{}[{}]", self.base_text(*base), self.index_text(*index))
            }
            _ => "this value".to_string(),
        }
    }

    /// An index as written in messages: a name or a number, or `_` for
    /// anything else.
    pub(crate) fn index_text(&self, index: ExprId) -> String {
        match &self.m.expr(index).kind {
            ExprKind::Name(sym) => self.name(*sym).to_string(),
            ExprKind::Int(v) => v.to_string(),
            _ => "_".to_string(),
        }
    }

    /// `place_text` of the base of a field access or an index: `(*r).x`
    /// needs the parentheses.
    pub(crate) fn base_text(&self, base: ExprId) -> String {
        match self.m.expr(base).kind {
            ExprKind::Deref(_) => format!("({})", self.place_text(base)),
            _ => self.place_text(base),
        }
    }

    /// The root variable of a place expression, if it has one: `p` for
    /// `p.x.y` and `*p`.
    fn place_root(&self, e: ExprId) -> Option<LocalId> {
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => match self.t.res.get(&e) {
                Some(Res::Local(l)) => Some(*l),
                _ => None,
            },
            ExprKind::Field(base, _)
            | ExprKind::TupleField(base, _, _)
            | ExprKind::Deref(base)
            | ExprKind::Index(base, _) => self.place_root(*base),
            _ => None,
        }
    }

    /// A hint for mutating through a `&` reference: methods should take
    /// `&mut self`, functions `&mut T`.
    pub(crate) fn behind_ref_hint(&self, e: ExprId) -> String {
        let root = self.place_root(e);
        let is_param = root.is_some_and(|l| self.is_param(l));
        match root {
            Some(l) if is_param && self.name(self.t.local(l).name) == "self" => {
                "take `&mut self` to modify the value in a method".to_string()
            }
            Some(l) if is_param => format!(
                "give `{}` a `&mut` type to modify what it points to",
                self.name(self.t.local(l).name)
            ),
            _ => "a `&` reference only allows reading; borrow with `&mut` to modify".to_string(),
        }
    }

    /// `&a` or `&mut a`. The expected pointee type flows into `a`, so
    /// `f(&1)` works for an `&u8` parameter. `&mut` needs a place that may
    /// be mutated (E0302); a value that isn't a place is borrowed from a
    /// temporary. A borrowed function can't be borrowed again (E0310).
    fn ref_expr(&mut self, mutable: bool, a: ExprId, expected: Option<Ty>) -> Ty {
        let hint = match expected.and_then(|t| self.t.tcx.fn_ty(t)) {
            // `&f` is passed as a `&fn(..)`. A closure after a plain `&` is
            // a `fn` even for a `&mut fn(..)`, which takes a `&fn(..)` too.
            Some(f) if f.borrowed => Some(self.t.tcx.intern_fn(FnTy {
                mutable: f.mutable && mutable,
                borrowed: false,
                ..f
            })),
            _ => expected.and_then(|t| self.t.tcx.pointee(t)).map(|(t, _)| t),
        };
        // The value in a variable can't become a `dyn` type while it is
        // borrowed.
        let hint = hint.filter(|&t| !self.is_place_form(a) || self.t.tcx.dyn_inside(t).is_none());
        let ty = self.expr_with(a, hint);
        if self.t.tcx.fn_ty(ty).is_some_and(|f| f.borrowed) {
            self.ref_to_borrowed_fn(a, ty);
            return Ty::ERROR;
        }
        if mutable {
            self.check_mut_borrow(a, None);
        }
        if matches!(ty, Ty::ERROR | Ty::NEVER) {
            return ty;
        }
        self.t.tcx.intern(TyKind::Ref(mutable, ty))
    }

    /// `*a`: the value `a` points to, or the contents of box or `Rc` `a`
    /// (E0219 for other types).
    fn deref_expr(&mut self, e: ExprId, a: ExprId) -> Ty {
        let ty = self.expr(a);
        if matches!(ty, Ty::ERROR | Ty::NEVER) {
            return ty;
        }
        match self.t.tcx.deref_target(ty) {
            Some(inner) => inner,
            None => {
                let span = self.span(e);
                let msg = format!("type `{}` cannot be dereferenced", self.ty_name(ty));
                self.err(
                    Diagnostic::error("E0219", msg)
                        .primary(span, "`*` needs a reference or a box")
                        .hint(
                            "only `&T`, `&mut T`, `Box[T]` and `Rc[T]` values can be dereferenced",
                        ),
                );
                Ty::ERROR
            }
        }
    }

    fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
        let lhs_span = self.span(lhs);
        let is_place = self.is_place_form(lhs);
        let lhs_ty = if is_place { self.expr(lhs) } else { Ty::ERROR };
        match self.place_mutability(lhs) {
            PlaceMut::NotPlace if !is_place || lhs_ty != Ty::ERROR => {
                self.expr(rhs);
                self.err(
                    Diagnostic::error("E0213", "invalid left-hand side of assignment")
                        .primary(lhs_span, "cannot assign to this expression"),
                );
                return Ty::UNIT;
            }
            PlaceMut::Local(l) if !self.t.local(l).mutable => {
                let info = self.t.local(l).clone();
                let msg = format!(
                    "cannot assign to immutable variable `{}`",
                    self.name(info.name)
                );
                self.err(
                    Diagnostic::error("E0208", msg)
                        .primary(lhs_span, "cannot assign")
                        .secondary(info.span, "declared here")
                        .hint(self.immutable_hint(l)),
                );
            }
            PlaceMut::BehindRef(false) => {
                let why = self.read_only(lhs, None);
                let msg = format!(
                    "cannot assign to `{}`, which is {}",
                    self.place_text(lhs),
                    why.place
                );
                let label = if why.in_rc {
                    "cannot assign to the value in an `Rc`"
                } else {
                    "cannot assign through a `&` reference"
                };
                self.err(
                    Diagnostic::error("E0302", msg)
                        .primary(lhs_span, label)
                        .hint(why.hint),
                );
            }
            _ => {}
        }
        if self.needs_size(lhs_ty, lhs_span, "an assignment") {
            self.expr(rhs);
            return Ty::UNIT;
        }
        // `s += t` on strings is lowered as `s.push_str(&t)`.
        if op == Some(BinOp::Add) && lhs_ty == Ty::STRING {
            self.string_sig(StringMethod::PushStr);
        }
        // Compound assignment exists only for `+ - * / %` (see the lexer).
        match op {
            Some(op) if lhs_ty != Ty::ERROR && !self.operator_applies(op, lhs_ty) => {
                self.op_error(lhs_span, &format!("{}=", op.as_str()), lhs_ty);
                self.expr(rhs);
            }
            _ => {
                self.expect(rhs, lhs_ty);
            }
        }
        Ty::UNIT
    }

    fn struct_lit(
        &mut self,
        e: ExprId,
        name: ExprId,
        fields: &[FieldInit],
        expected: Option<Ty>,
    ) -> Ty {
        let span = self.span(name);
        let path = match (&self.m.expr(name).kind, self.bracketed(name)) {
            (&ExprKind::Name(sym), _) => Ident { sym, span }.into(),
            (&ExprKind::Field(base, item), _) if !self.is_variable(base) => {
                let ExprKind::Name(sym) = self.m.expr(base).kind else {
                    unreachable!("the parser only allows a name");
                };
                let span = self.span(base);
                let path = Path {
                    package: Some(Ident { sym, span }),
                    name: item,
                };
                // It may also not be imported.
                if !self.check_path(path, PathKind::Type) {
                    for f in fields {
                        self.expr(f.value);
                    }
                    return Ty::ERROR;
                }
                path
            }
            (_, Some((name, _))) => name,
            // `v[0] { .. }` or `p.x { .. }`, where `v` and `p` are variables.
            _ => {
                for f in fields {
                    self.expr(f.value);
                }
                let d = Diagnostic::error("E0204", "expected the name of a struct before `{`")
                    .primary(span, "not a struct");
                self.err(self.hidden_package_note(d, name));
                return Ty::ERROR;
            }
        };
        // A struct is found even if a variable has its name.
        let found = match self.m.expr(name).kind {
            ExprKind::Name(_) if self.name(path.name.sym) == "Self" => {
                self.self_ty.map(TypeRef::Ty)
            }
            ExprKind::Name(_) | ExprKind::Field(..) => self.find_type(path),
            _ => self.type_ref(name),
        };
        self.t.expr_ty[name.0 as usize] = Ty::UNIT;
        let name = Ident {
            sym: path.name.sym,
            span,
        };
        let Some(decl) = found else {
            for f in fields {
                self.expr(f.value);
            }
            let msg = format!(
                "cannot find struct `{}` in this scope",
                self.path_text(path)
            );
            let d = Diagnostic::error("E0204", msg).primary(name.span, "not found");
            self.err(self.similar_name_hint(d, name.sym, self.type_names()));
            return Ty::ERROR;
        };
        if decl == TypeRef::Ty(Ty::ERROR) {
            // The type wasn't found or isn't valid; that is reported
            // already.
            for f in fields {
                self.expr(f.value);
            }
            return Ty::ERROR;
        }
        let ty = self.decl_ty(decl);
        if self.t.tcx.adt_of(ty).is_none() {
            for f in fields {
                self.expr(f.value);
            }
            let msg = format!("`{}` is not a struct", self.ty_name(ty));
            self.err(Diagnostic::error("E0235", msg).primary(name.span, "not a struct"));
            return Ty::ERROR;
        }
        let def = self.t.tcx.adt_of(ty).unwrap().1.clone();
        let def_name = self.t.tcx.adt_name(&def);
        if def.is_enum() {
            for f in fields {
                self.expr(f.value);
            }
            let msg = format!("`{def_name}` is an enum, not a struct");
            let hint = match def.variants().first() {
                Some(v) => {
                    format!("build a value from a variant, e.g. `{def_name}.{}`", v.name)
                }
                None => "this enum has no variants, so it has no values".to_string(),
            };
            self.err(
                Diagnostic::error("E0235", msg)
                    .primary(name.span, "not a struct")
                    .hint(hint),
            );
            return Ty::ERROR;
        }
        if self.hidden_field(ty).is_some() {
            self.cannot_build(ty, name.span, fields);
            return Ty::ERROR;
        }
        let mut seen: Vec<(Symbol, Span)> = vec![];
        // The values of a generic struct's fields are checked together, to
        // find its type arguments.
        let mut operands = vec![];
        for f in fields {
            let Some(i) = def.field_index(f.name.sym) else {
                self.expr(f.value);
                let msg = format!(
                    "struct `{def_name}` has no field named `{}`",
                    self.name(f.name.sym)
                );
                let d = Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field");
                self.err(self.similar_name_hint(d, f.name.sym, self.field_names(ty)));
                continue;
            };
            if let Some(&(_, first)) = seen.iter().find(|(s, _)| *s == f.name.sym) {
                self.expr(f.value);
                let msg = format!("field `{}` specified more than once", self.name(f.name.sym));
                self.err(
                    Diagnostic::error("E0223", msg)
                        .primary(f.name.span, "used again here")
                        .secondary(first, "first used here"),
                );
                continue;
            }
            seen.push((f.name.sym, f.name.span));
            let field_ty = def.fields()[i].ty;
            match decl {
                TypeRef::Ty(_) => {
                    self.expect(f.value, field_ty);
                }
                TypeRef::Template(_) => operands.push((f.value, field_ty)),
            }
        }
        let missing: Vec<String> = def
            .fields()
            .iter()
            .filter(|fd| !seen.iter().any(|(s, _)| *s == fd.sym))
            .map(|fd| format!("`{}`", fd.name))
            .collect();
        if !missing.is_empty() {
            let msg = format!(
                "missing field(s) {} in initializer of `{def_name}`",
                missing.join(", ")
            );
            let span = self.span(e);
            self.err(
                Diagnostic::error("E0221", msg)
                    .primary(span, format!("missing {}", missing.join(", "))),
            );
        }
        match decl {
            TypeRef::Ty(ty) => ty,
            TypeRef::Template(t) => {
                let example = format!("{} {{ .. }}", self.type_example(t));
                let site = Site {
                    e,
                    span: name.span,
                    what: format!("type `{def_name}`"),
                    example: Some(example),
                    generics: self.t.tcx.template(t).params.clone(),
                    from_impl: 0,
                    known: vec![],
                    operands,
                    ret: ty,
                    broken: !missing.is_empty(),
                };
                match self.infer(site, expected) {
                    Some(args) => self.t.tcx.instance(t, args),
                    None => Ty::ERROR,
                }
            }
        }
    }

    /// E0501 for a literal of the struct `ty`, which has fields that are
    /// private here. `name` is where the literal names the type.
    fn cannot_build(&mut self, ty: Ty, name: Span, fields: &[FieldInit]) {
        let (_, def) = self.t.tcx.adt_of(ty).expect("a struct");
        let is_private = |f: &&FieldInit| {
            let field = def.fields().iter().find(|d| d.sym == f.name.sym);
            field.is_some_and(|field| !self.can_use_field(ty, field))
        };
        let private: Vec<Ident> = fields.iter().filter(is_private).map(|f| f.name).collect();
        let types: Vec<(Symbol, Ty)> = def.fields().iter().map(|f| (f.sym, f.ty)).collect();
        if private.is_empty() {
            let text = self.t.tcx.adt_name(def);
            let msg = format!("`{text}` has private fields, so it can't be built here");
            let d = Diagnostic::error("E0501", msg)
                .primary(name, "only its own package can do that")
                .secondary(def.span, "declared here");
            let new = self.interner.find("new").and_then(|sym| {
                let id = self.usable_method_of(ty, sym)?;
                self.t.fn_info(id).receiver.is_none().then_some(id)
            });
            self.err(match new {
                Some(_) => d.hint(format!("call `{text}.new(..)` instead")),
                None => d,
            });
        }
        for f in private {
            self.private_field(ty, f);
        }
        for f in fields {
            // Without it, `vec[]` would be one more error.
            let ty = types.iter().find(|t| t.0 == f.name.sym).map(|t| t.1);
            self.expr_with(f.value, ty.filter(|ty| !self.t.tcx.has_param(*ty)));
        }
    }

    /// Whether `e` is the name of a variable.
    fn is_variable(&self, e: ExprId) -> bool {
        matches!(self.m.expr(e).kind, ExprKind::Name(sym) if self.is_local(sym))
    }

    /// `d`, about the path `e`, with a note if that starts with a variable
    /// that has the name of an import.
    fn hidden_package_note(&self, d: Diagnostic, e: ExprId) -> Diagnostic {
        let base = match self.m.expr(e).kind {
            ExprKind::Index(base, _) | ExprKind::TypeArgs(base, _) => base,
            _ => e,
        };
        if let ExprKind::Field(package, _) = self.m.expr(base).kind
            && let ExprKind::Name(sym) = self.m.expr(package).kind
            && self.import_span(sym).is_some()
        {
            let text = self.name(sym);
            return d.note(format!(
                "`{text}` is a variable here, which hides the package `{text}`"
            ));
        }
        d
    }

    /// `Stack[int]`: how to write a generic type with type arguments.
    fn type_example(&self, t: TemplateId) -> String {
        let def = self.t.tcx.template(t);
        let ints = vec!["int"; def.params.len()].join(", ");
        format!("{}[{ints}]", self.t.tcx.template_name(def))
    }

    // ----- control flow --------------------------------------------------

    fn break_expr(&mut self, span: Span, value: Option<ExprId>) -> Ty {
        let hint = self
            .loops
            .last()
            .and_then(|cx| cx.break_ty.filter(|t| *t != Ty::NEVER).or(cx.expected));
        let value_ty = value.map(|v| self.expr_with(v, hint)).unwrap_or(Ty::UNIT);
        let Some(cx) = self.loops.last() else {
            let d = Diagnostic::error("E0209", "`break` outside of a loop").primary(span, "");
            let d = self.loop_outside_note(d);
            self.err(d);
            return Ty::NEVER;
        };
        if value.is_some() && cx.kind != LoopKind::Loop {
            let label = format!("cannot break with a value from `{}`", cx.kind.keyword());
            self.err(
                Diagnostic::error(
                    "E0210",
                    "`break` with a value is only allowed inside `loop`",
                )
                .primary(span, label),
            );
            return Ty::NEVER;
        }
        let cur = cx.break_ty.unwrap_or(Ty::NEVER);
        let joined = self.join(cur, value_ty, span);
        if !matches!(joined, Ty::NEVER | Ty::ERROR) {
            self.loops.last_mut().unwrap().break_ty = Some(joined);
        }
        Ty::NEVER
    }

    // ----- names and calls -----------------------------------------------

    pub(crate) fn lookup(&self, sym: Symbol) -> Option<Res> {
        for scope in self.scopes.iter().rev() {
            if let Some(&l) = scope.get(&sym) {
                return Some(Res::Local(l));
            }
        }
        if let Some(&f) = self.names().fns.get(&sym) {
            return Some(Res::Fn(f));
        }
        Some(Res::Builtin(match self.name(sym) {
            "print" => Builtin::Print,
            "println" => Builtin::Println,
            "eprintln" => Builtin::Eprintln,
            "format" => Builtin::Format,
            "panic" => Builtin::Panic,
            "assert" => Builtin::Assert,
            "assert_eq" => Builtin::AssertEq,
            "read_line" => Builtin::ReadLine,
            "read_file" => Builtin::ReadFile,
            "chan" => Builtin::Chan,
            _ => return None,
        }))
    }

    /// `lookup` for a path, which doesn't start with a variable.
    fn lookup_path(&self, path: Path) -> Option<Res> {
        match path.package {
            Some(_) => self.find_fn(path).map(Res::Fn),
            None => self.lookup(path.name.sym),
        }
    }

    fn name_expr(&mut self, e: ExprId, sym: Symbol, expected: Option<Ty>) -> Ty {
        let span = self.span(e);
        let res = self.lookup(sym);
        if res.is_none() {
            if let Some((ty, vi)) = self.expected_variant(expected, sym) {
                return self.variant_ctor(e, TypeRef::Ty(ty), vi, None, span, expected);
            }
            if BuiltinEnum::of_variant(sym).is_some() {
                return self.prelude_variant(e, sym, None, expected, span);
            }
        }
        match res {
            Some(Res::Local(l)) => {
                self.t.res.insert(e, Res::Local(l));
                self.t.local(l).ty
            }
            Some(Res::Fn(id)) => {
                let what = format!("function `{}`", self.name(sym));
                self.fn_value(e, id, span, what, vec![], expected)
            }
            Some(Res::Builtin(_)) => {
                self.builtin_as_value(sym, span);
                Ty::ERROR
            }
            None if self.import_span(sym).is_some() => {
                self.package_as_value(sym, span);
                Ty::ERROR
            }
            None if self.names().traits.contains_key(&sym) => {
                let msg = format!(
                    "`{}` is a trait and cannot be used as a value",
                    self.name(sym)
                );
                self.err(Diagnostic::error("E0201", msg).primary(span, "not a value"));
                Ty::ERROR
            }
            None => {
                let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
                let d = self.similar_name_hint(d, sym, self.local_names());
                let d = self.variant_hint(d, sym);
                let d = self.std_hint(d, sym);
                self.err(d);
                Ty::ERROR
            }
        }
    }

    /// E0201 for the name `sym` of a package, used on its own.
    fn package_as_value(&mut self, sym: Symbol, span: Span) {
        // Not an unused import too.
        let _ = self.find_fn(Path {
            package: Some(Ident { sym, span }),
            name: Ident { sym, span },
        });
        let text = self.name(sym);
        self.err(
            Diagnostic::error("E0201", format!("`{text}` is a package, not a value"))
                .primary(span, "not a value")
                .hint(format!("name something in it: `{text}.name`")),
        );
    }

    /// The function `base.name`, if `base` is a package that has it.
    pub(crate) fn package_fn(&self, base: ExprId, name: Ident) -> Option<FnId> {
        self.find_fn(Path {
            package: Some(self.package_name(base)?),
            name,
        })
    }

    /// The function `base.name`, where `base` is a package. Reports what is
    /// wrong if there is none.
    fn checked_package_fn(&mut self, base: ExprId, name: Ident) -> Option<(FnId, String)> {
        self.type_name_expr(base);
        let path = Path {
            package: self.package_name(base),
            name,
        };
        if !self.check_path(path, PathKind::Fn) {
            return None;
        }
        let id = self.find_fn(path)?;
        Some((id, format!("function `{}`", self.path_text(path))))
    }

    /// `base.name`, where `base` is a package: one of its functions as a
    /// value.
    fn package_value(&mut self, e: ExprId, base: ExprId, name: Ident, expected: Option<Ty>) -> Ty {
        match self.checked_package_fn(base, name) {
            Some((id, what)) => self.fn_value(e, id, name.span, what, vec![], expected),
            None => Ty::ERROR,
        }
    }

    /// `base.name(args)`, where `base` is a package: a call of one of its
    /// functions.
    pub(crate) fn package_call(
        &mut self,
        e: ExprId,
        base: ExprId,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        let Some((id, what)) = self.checked_package_fn(base, name) else {
            self.check_args_only(args);
            return Ty::ERROR;
        };
        // Recorded even if the arguments are wrong, so that `&` in them
        // counts as a call argument (E0310).
        self.t.method.insert(e, MethodRes::Assoc(id));
        self.call_fn(e, id, name.span, what, vec![], args, expected)
    }

    /// E0207 for the built-in function `sym` used as a value.
    fn builtin_as_value(&mut self, sym: Symbol, span: Span) {
        let msg = format!(
            "`{}` is a built-in function and cannot be used as a value",
            self.name(sym)
        );
        self.err(
            Diagnostic::error("E0207", msg)
                .primary(span, "")
                .hint("did you mean to call it?"),
        );
    }

    /// E0207 for `String.len` and the like, a method of a built-in type
    /// used as a value. False if `base.name` isn't one.
    fn builtin_method_value(&mut self, base: ExprId, name: Ident) -> bool {
        let method = self.name(name.sym).to_string();
        let owner = if self.is_builtin_name(base, "String") {
            (method == "new" || StringMethod::named(&method).is_some()).then_some("String")
        } else if self.is_builtin_name(base, "Vec") {
            let known = VecMethod::named(&method).is_some() || VecFn::named(&method).is_some();
            (method == "new" || known).then_some("Vec")
        } else if self.is_builtin_name(base, "Box") {
            matches!(method.as_str(), "new" | "into_inner").then_some("Box")
        } else {
            None
        };
        let Some(owner) = owner else {
            return false;
        };
        let msg = format!("`{owner}.{method}` is built in and cannot be used as a value");
        let span = self.span(base).to(name.span);
        self.err(
            Diagnostic::error("E0207", msg)
                .primary(span, "")
                .hint("call it in a closure, `fn(..) => ...`"),
        );
        true
    }

    /// The function `id` as a value, written as `e`: `double`, `id[int]` or
    /// `Shape.area`. A method takes its receiver as the first argument. For
    /// a generic function, `known` are its first type arguments; the others
    /// come from the expected type. The value takes the expected kind of
    /// function: nothing is captured, so every kind will do.
    pub(crate) fn fn_value(
        &mut self,
        e: ExprId,
        id: FnId,
        span: Span,
        what: String,
        known: Vec<Ty>,
        expected: Option<Ty>,
    ) -> Ty {
        let info = self.t.fn_info(id).clone();
        let mut sig = info.sig.params;
        sig.push(info.sig.ret);
        // Its declaration is wrong, and reported.
        if sig.contains(&Ty::ERROR) {
            return Ty::ERROR;
        }
        let mut ty = self.t.tcx.intern(TyKind::Fn {
            mutable: false,
            sig,
        });
        if !info.generics.is_empty() {
            let own = self.fn_own_params(id);
            let from_impl = info.generics.len() - own;
            let site = Site {
                e,
                span,
                what,
                example: self.fn_example(id),
                generics: info.generics.clone(),
                from_impl,
                known,
                operands: vec![],
                ret: ty,
                broken: false,
            };
            let Some(args) = self.infer(site, expected) else {
                return Ty::ERROR;
            };
            let map = info.generics.into_iter().zip(args.iter().copied());
            ty = self.t.tcx.subst(ty, &map.collect());
            self.t.type_args.insert(e, args);
        }
        self.t.fn_values.insert(e, id);
        match expected {
            Some(expected) if self.same_sig(ty, expected) => expected,
            _ => ty,
        }
    }

    /// Whether `a` and `b` are function types of any kind that take and
    /// return the same types.
    pub(crate) fn same_sig(&self, a: Ty, b: Ty) -> bool {
        match (self.t.tcx.fn_ty(a), self.t.tcx.fn_ty(b)) {
            (Some(a), Some(b)) => a.params == b.params && a.ret == b.ret,
            _ => false,
        }
    }

    /// Checks the arguments of a call that is wrong itself. What a closure
    /// among them takes would follow from the call.
    pub(crate) fn check_args_only(&mut self, args: &[ExprId]) {
        for &a in args {
            let closure = matches!(self.m.expr(a).kind, ExprKind::Closure(_));
            self.expr_with(a, closure.then_some(Ty::ERROR));
        }
    }

    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId], expected: Option<Ty>) -> Ty {
        let span = self.span(callee);
        if let Some((name, items)) = self.bracketed(callee)
            && let Some(ty) = self.call_with_type_args(call, callee, name, &items, args, expected)
        {
            return ty;
        }
        let ExprKind::Name(sym) = self.m.expr(callee).kind else {
            return self.call_value(call, callee, args);
        };
        let res = self.lookup(sym);
        if let Some(Res::Local(_)) = res {
            return self.call_value(call, callee, args);
        }
        self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
        if res.is_none() {
            if let Some((ty, vi)) = self.expected_variant(expected, sym) {
                return self.variant_ctor(call, TypeRef::Ty(ty), vi, Some(args), span, expected);
            }
            if BuiltinEnum::of_variant(sym).is_some() {
                return self.prelude_variant(call, sym, Some(args), expected, span);
            }
        }
        match res {
            None if self.import_span(sym).is_some() => {
                self.check_args_only(args);
                self.package_as_value(sym, span);
                Ty::ERROR
            }
            None => {
                self.check_args_only(args);
                let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
                let d = self.similar_name_hint(d, sym, self.fn_names());
                let d = self.variant_hint(d, sym);
                let d = self.std_hint(d, sym);
                self.err(d);
                Ty::ERROR
            }
            Some(Res::Local(_)) => unreachable!("a value"),
            Some(Res::Fn(id)) => {
                self.t.res.insert(callee, Res::Fn(id));
                let what = format!("function `{}`", self.name(sym));
                self.call_fn(call, id, span, what, vec![], args, expected)
            }
            Some(Res::Builtin(Builtin::Chan)) => self.chan_call(call, callee, None, args, expected),
            Some(Res::Builtin(b)) => {
                self.t.res.insert(callee, Res::Builtin(b));
                self.builtin_call(call, b, sym, args)
            }
        }
    }

    /// The call `callee(args)` of a function value: `f`, `v[i]`,
    /// `(h.cb)`, `make()`. It is found through references and boxes, like
    /// a method's receiver. E0214 if the callee isn't a function.
    fn call_value(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
        let ty = self.expr(callee);
        let Some(f) = self.t.tcx.fn_ty(self.t.tcx.auto_deref(ty)) else {
            // From here on, the callee is an error, so that the ownership
            // checks don't look at the call.
            self.t.expr_ty[callee.0 as usize] = Ty::ERROR;
            self.check_args_only(args);
            if ty != Ty::ERROR {
                let d = match self.m.expr(callee).kind {
                    ExprKind::Name(sym) => {
                        let msg = format!("`{}` is a variable, not a function", self.name(sym));
                        Diagnostic::error("E0214", msg).primary(self.span(callee), "not a function")
                    }
                    _ => Diagnostic::error("E0214", "this expression cannot be called").primary(
                        self.span(callee),
                        format!("this is a `{}`, not a function", self.ty_name(ty)),
                    ),
                };
                self.err(d);
            }
            return Ty::ERROR;
        };
        let what = match self.is_place_form(callee) {
            true => format!("function `{}`", self.place_text(callee)),
            false => "this function".to_string(),
        };
        self.check_call_args(call, &what, &f.params, args);
        if f.mutable {
            self.check_mut_callee(callee, None);
        }
        f.ret
    }

    /// E0302 if the `mut fn` or `&mut fn` that `callee` leads to can't be
    /// called there: that changes it, so it must not be behind a `&`, and
    /// one that a variable owns needs a `var`. For `h.cb(x)`, `callee` is
    /// `h` and `field` is `cb`.
    pub(crate) fn check_mut_callee(&mut self, callee: ExprId, field: Option<Ident>) {
        let ty = self.t.ty(callee);
        let text = self.callee_text(callee, field);
        let span = match field {
            Some(name) => self.span(callee).to(name.span),
            None => self.span(callee),
        };
        let place = match self.t.tcx.deref_mutability(ty) {
            Some(mutable) => PlaceMut::BehindRef(mutable && !self.behind_shared(callee)),
            None => self.place_mutability(callee),
        };
        // A `&mut fn` may be called from any variable that holds it.
        let borrowed = field.is_none()
            && (self.t.tcx.fn_ty(self.t.tcx.auto_deref(ty))).is_some_and(|f| f.borrowed);
        match place {
            PlaceMut::Local(l) if !borrowed && !self.t.local(l).mutable => {
                let msg =
                    format!("cannot call `{text}`, a `mut fn`, as it is not declared as mutable");
                let d = Diagnostic::error("E0302", msg)
                    .primary(span, "calling it may change what it holds")
                    .secondary(self.t.local(l).span, "declared here")
                    .hint(self.immutable_hint(l));
                self.err(d);
            }
            PlaceMut::BehindRef(false) => {
                let why = self.read_only(callee, Some(self.t.tcx.auto_deref(ty)));
                let msg = format!(
                    "cannot call `{text}`, a function that may change what it holds, {}",
                    why.place
                );
                let d = Diagnostic::error("E0302", msg)
                    .primary(span, "calling it needs unshared access")
                    .hint(why.hint);
                self.err(d);
            }
            PlaceMut::NotPlace | PlaceMut::Local(_) | PlaceMut::BehindRef(true) => {}
        }
    }

    /// The call `callee(args)` where `callee` is `name[items]` and `name`
    /// isn't a variable. `None` if that isn't a call with type arguments,
    /// but of something that can't be called.
    fn call_with_type_args(
        &mut self,
        call: ExprId,
        callee: ExprId,
        path: Path,
        items: &[ExprId],
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Option<Ty> {
        let types = items.iter().all(|&i| self.looks_like_type(i));
        let (name, text) = (path.name, self.path_text(path));
        if path.package.is_some() && !self.names_type(path) && !self.check_path(path, PathKind::Fn)
        {
            self.type_name_expr(callee);
            self.check_args_only(args);
            return Some(Ty::ERROR);
        }
        let id = match self.lookup_path(path) {
            // `f[0](x)`: a function has no elements.
            Some(Res::Fn(id)) => id,
            Some(Res::Local(_)) => return None,
            Some(Res::Builtin(Builtin::Chan)) if path.package.is_none() => {
                return Some(self.chan_call(call, callee, Some(items), args, expected));
            }
            Some(Res::Builtin(_)) if types => {
                self.check_args_only(args);
                let msg = format!("function `{text}` takes no type arguments");
                self.err(
                    Diagnostic::error("E0236", msg)
                        .primary(self.span(callee), "unexpected type arguments")
                        .hint(format!("write just `{text}`")),
                );
                return Some(Ty::ERROR);
            }
            None if types && self.find_type(path).is_some() => return None,
            None if types => {
                self.check_args_only(args);
                if BuiltinEnum::of_variant(name.sym).is_some() {
                    let msg = format!("variant `{text}` takes no type arguments");
                    self.err(
                        Diagnostic::error("E0236", msg)
                            .primary(self.span(callee), "unexpected type arguments")
                            .hint("give the value a type instead, e.g. with `let`"),
                    );
                    return Some(Ty::ERROR);
                }
                let msg = format!("cannot find function `{text}` in this scope");
                let d =
                    Diagnostic::error("E0201", msg).primary(name.span, "not found in this scope");
                let d = self.similar_name_hint(d, name.sym, self.fn_names());
                self.err(self.variant_hint(d, name.sym));
                return Some(Ty::ERROR);
            }
            Some(Res::Builtin(_)) | None => return None,
        };
        let arity = self.t.fn_info(id).generics.len();
        if arity == 0 && !types {
            return None;
        }
        self.type_exprs.insert(callee);
        self.t.expr_ty[callee.0 as usize] = Ty::UNIT;
        // Recorded even if the type arguments are wrong, so that `&` in the
        // arguments counts as a call argument (E0310).
        self.t.res.insert(callee, Res::Fn(id));
        let known = self.fn_type_args(callee, id, items);
        let what = format!("function `{text}`");
        Some(self.call_fn(call, id, name.span, what, known, args, expected))
    }

    /// The type arguments `items` of the function `id`, written as `e`:
    /// `f[int]`. E0236 if their number is wrong; all are `Ty::ERROR` then.
    fn fn_type_args(&mut self, e: ExprId, id: FnId, items: &[ExprId]) -> Vec<Ty> {
        let text = self.name(self.t.fn_info(id).name).to_string();
        let arity = self.t.fn_info(id).generics.len();
        if arity == items.len() {
            items.iter().map(|&i| self.type_arg(i)).collect()
        } else {
            let msg = match arity {
                0 => format!("function `{text}` takes no type arguments"),
                _ => format!(
                    "function `{text}` takes {} but {} were supplied",
                    count(arity),
                    items.len()
                ),
            };
            let d = Diagnostic::error("E0236", msg);
            self.err(match arity {
                0 => d
                    .primary(self.span(e), "unexpected type arguments")
                    .hint(format!("write just `{text}`")),
                _ => d.primary(self.span(e), format!("expected {}", count(arity))),
            });
            vec![Ty::ERROR; arity]
        }
    }

    /// `e`, which is `name[items]` where `name` isn't a variable, as a
    /// value: a function with type arguments, or an error.
    pub(crate) fn bracketed_value(
        &mut self,
        e: ExprId,
        path: Path,
        items: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        if path.package.is_some() {
            self.type_name_expr(e);
            if !self.names_type(path) && !self.check_path(path, PathKind::Fn) {
                return Ty::ERROR;
            }
        }
        let Some(Res::Fn(id)) = self.lookup_path(path) else {
            return self.type_args_as_value(path, self.span(e));
        };
        self.type_exprs.insert(e);
        let known = self.fn_type_args(e, id, items);
        if known.is_empty() || known.contains(&Ty::ERROR) {
            return Ty::ERROR;
        }
        let what = format!("function `{}`", self.path_text(path));
        self.fn_value(e, id, path.name.span, what, known, expected)
    }

    /// `name[..]`, where `name` isn't a variable, used as a value.
    pub(crate) fn type_args_as_value(&mut self, path: Path, span: Span) -> Ty {
        let (name, text) = (path.name, self.path_text(path));
        if let Some(Res::Builtin(_)) = self.lookup_path(path) {
            self.builtin_as_value(name.sym, span);
            return Ty::ERROR;
        }
        let d = if self.find_type(path).is_some() || crate::check::is_builtin_type_name(&text) {
            let msg = format!("`{text}` is a type and cannot be used as a value");
            Diagnostic::error("E0201", msg).primary(span, "not a value")
        } else {
            let msg = format!("cannot find value `{text}` in this scope");
            let d = Diagnostic::error("E0201", msg).primary(name.span, "not found in this scope");
            let names = self.type_names().into_iter().chain(self.fn_names());
            self.similar_name_hint(d, name.sym, names.chain(self.local_names()))
        };
        self.err(d);
        Ty::ERROR
    }

    /// Checks a call of the function `id` with `args` (without the
    /// receiver) and returns its type. For a generic function, `known` are
    /// its first type arguments; the others are worked out and all are
    /// recorded.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn call_fn(
        &mut self,
        call: ExprId,
        id: FnId,
        span: Span,
        what: String,
        known: Vec<Ty>,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        let info = self.t.fn_info(id).clone();
        let params = &info.sig.params[usize::from(info.receiver.is_some())..];
        if info.generics.is_empty() {
            self.check_call_args(call, &what, params, args);
            return info.sig.ret;
        }
        let broken = !self.check_arg_count(call, &what, params, args);
        let own = self.fn_own_params(id);
        let from_impl = info.generics.len() - own;
        let example = self.fn_example(id).map(|f| format!("{f}(..)"));
        let site = Site {
            e: call,
            span,
            what,
            example,
            generics: info.generics.clone(),
            from_impl,
            known,
            operands: args.iter().copied().zip(params.iter().copied()).collect(),
            ret: info.sig.ret,
            broken,
        };
        let type_args = self.infer(site, expected);
        for &extra in args.iter().skip(params.len()) {
            self.expr(extra);
        }
        let Some(type_args) = type_args else {
            return Ty::ERROR;
        };
        let map = info.generics.into_iter().zip(type_args.iter().copied());
        let ret = self.t.tcx.subst(info.sig.ret, &map.collect());
        self.t.type_args.insert(call, type_args);
        ret
    }

    /// `f[int]` or `Stack[int].new`: how to write the generic function `id`
    /// with its type arguments, if it can be.
    fn fn_example(&self, id: FnId) -> Option<String> {
        let info = self.t.fn_info(id);
        let own = self.fn_own_params(id);
        match info.owner {
            None => {
                let ints = vec!["int"; own].join(", ");
                let home = self.fn_home(id);
                let name = self.t.tcx.qualified(Some(home), self.name(info.name));
                Some(format!("{name}[{ints}]"))
            }
            // A method can only have its own parameters inferred.
            Some(_) if own > 0 => None,
            Some(owner) => match self.decl_of(owner) {
                Some(TypeRef::Template(t)) => {
                    Some(format!("{}.{}", self.type_example(t), self.name(info.name)))
                }
                Some(TypeRef::Ty(_)) | None => None,
            },
        }
    }

    /// E0203 if a call doesn't have an argument for each of `params`.
    pub(crate) fn check_arg_count(
        &mut self,
        call: ExprId,
        what: &str,
        params: &[Ty],
        args: &[ExprId],
    ) -> bool {
        if params.len() == args.len() {
            return true;
        }
        let msg = format!(
            "{what} takes {} argument(s) but {} were supplied",
            params.len(),
            args.len()
        );
        let call_span = self.span(call);
        self.err(Diagnostic::error("E0203", msg).primary(call_span, ""));
        false
    }

    /// Checks call arguments against parameter types (E0203 on a count
    /// mismatch; extra arguments are still checked).
    pub(crate) fn check_call_args(
        &mut self,
        call: ExprId,
        what: &str,
        params: &[Ty],
        args: &[ExprId],
    ) {
        self.check_arg_count(call, what, params, args);
        for (i, a) in args.iter().enumerate() {
            match params.get(i) {
                Some(&p) => {
                    self.expect_arg(*a, p);
                }
                None => {
                    self.expr(*a);
                }
            }
        }
    }

    /// Checks call argument `a` against parameter type `param`.
    pub(crate) fn expect_arg(&mut self, a: ExprId, param: Ty) -> Ty {
        let ty = self.expr_with(a, Some(param));
        self.coerce_arg(a, ty, param);
        ty
    }

    /// Requires that the argument `a`, of type `ty`, can be passed as
    /// `param`; false if it can't, which is reported. A reference argument
    /// may be passed as a different reference type (see `ref_coercion`);
    /// the conversion is recorded for lowering.
    pub(crate) fn coerce_arg(&mut self, a: ExprId, ty: Ty, param: Ty) -> bool {
        // A named function whose parameter type wasn't known when it was
        // checked takes its kind now.
        if self.t.fn_values.contains_key(&a) && self.same_sig(ty, param) {
            self.t.expr_ty[a.0 as usize] = param;
            return true;
        }
        if let Some(boxes) = self.ref_coercion(ty, param, false) {
            self.t.coercions.insert(a, Coercion { boxes, to: param });
            return true;
        }
        if self.ref_coercion(ty, param, true).is_some() {
            let span = self.span(a);
            let msg = format!(
                "expected `{}`, found `{}`",
                self.ty_name(param),
                self.ty_name(ty)
            );
            self.err(
                Diagnostic::error("E0202", "mismatched types")
                    .primary(span, msg)
                    .hint(self.rc_as_mut_hint(ty).unwrap_or("a `&` reference only allows reading, so it can't be passed as `&mut`; borrow with `&mut` instead")),
            );
            return false;
        }
        if self.not_a_dyn_arg(a, ty, param) {
            return false;
        }
        self.coerce_expr(a, ty, param)
    }

    /// If a value of reference type `found` can be passed where the
    /// reference type `expected` is wanted, the number of boxes to look
    /// through: `&mut T` becomes `&T`, and a reference to a box becomes a
    /// reference to its contents (`&Box[T]` to `&T`, `&mut Box[T]` to
    /// `&mut T` or `&T`), through any number of boxes. An `Rc` is looked
    /// through too, but only to a `&T`. With `ignore_mutability`, also
    /// what would need a `&mut` to come out of a `&` or an `Rc`, for the
    /// error message.
    ///
    /// A reference to a function becomes a borrowed function: a `&` or
    /// `&mut` to a `fn` a `&fn` or `&mut fn`, but only a `&mut` to a
    /// `mut fn` a `&mut fn`, and never a `&fn`, which could run twice at a
    /// time. So a `mut fn` in an `Rc` can't be borrowed.
    ///
    /// A reference to a value with a trait becomes a reference to a `dyn`
    /// type of it.
    pub(crate) fn ref_coercion(
        &self,
        found: Ty,
        expected: Ty,
        ignore_mutability: bool,
    ) -> Option<u32> {
        if found == expected {
            return None;
        }
        let (mut inner, mut from_mut) = self.t.tcx.pointee(found)?;
        if let Some(to) = self.t.tcx.fn_ty(expected)
            && to.borrowed
            && !ignore_mutability
        {
            let mut boxes = 0;
            loop {
                inner = match (self.t.tcx.box_inner(inner), self.t.tcx.rc_inner(inner)) {
                    (Some(boxed), _) => boxed,
                    (_, Some(shared)) => {
                        from_mut = false;
                        shared
                    }
                    _ => break,
                };
                boxes += 1;
            }
            let from = self.t.tcx.fn_ty(inner).filter(|f| !f.borrowed)?;
            let allowed = !from.mutable || (from_mut && to.mutable);
            return (allowed && self.same_sig(inner, expected)).then_some(boxes);
        }
        let (target, to_mut) = self.t.tcx.pointee(expected)?;
        if to_mut && !from_mut && !ignore_mutability {
            return None;
        }
        let no_rc = to_mut && !ignore_mutability;
        let pointee = inner;
        let mut boxes = 0;
        while inner != target {
            let next = match self.t.tcx.box_inner(inner) {
                None if no_rc => None,
                boxed => boxed.or_else(|| self.t.tcx.rc_inner(inner)),
            };
            let Some(next) = next else {
                // `&Circle` for a `&dyn Shape`.
                let bound = self.t.tcx.dyn_of(target)?;
                return self.boxes_to_dyn(pointee, bound, no_rc);
            };
            inner = next;
            boxes += 1;
        }
        Some(boxes)
    }

    /// Adds "did you mean `E.V`?" when some user enum has a variant named
    /// `sym`.
    pub(crate) fn variant_hint(&self, d: Diagnostic, sym: Symbol) -> Diagnostic {
        match self.find_variant(sym) {
            Some(path) => d.hint(format!(
                "did you mean `{path}`? Variants can be written unqualified only where the enum type is expected"
            )),
            None => d,
        }
    }

    /// `E.V`, if the package declares an enum `E` with a variant `V` called
    /// `sym`.
    pub(crate) fn find_variant(&self, sym: Symbol) -> Option<String> {
        let enums = &self.names().enums;
        let path = |&decl: &TypeRef| {
            let (name, kind) = match decl {
                TypeRef::Ty(ty) => {
                    let (_, def) = self.t.tcx.adt_of(ty)?;
                    (&def.name, &def.kind)
                }
                TypeRef::Template(t) => {
                    let def = self.t.tcx.template(t);
                    (&def.name, &def.kind)
                }
            };
            let AdtKind::Enum(variants) = kind else {
                return None;
            };
            let v = variants.iter().find(|v| v.sym == sym)?;
            Some(format!("{name}.{}", v.name))
        };
        let is_plain = |decl: &&TypeRef| matches!(decl, TypeRef::Ty(_));
        let plain = enums.iter().filter(is_plain).find_map(path);
        plain.or_else(|| enums.iter().filter(|e| !is_plain(e)).find_map(path))
    }

    /// Whether an enum that this package may use has a variant called `sym`.
    pub(crate) fn is_variant_somewhere(&self, sym: Symbol) -> bool {
        let tcx = &self.t.tcx;
        let has = |&decl: &TypeRef| {
            let (home, kind) = match decl {
                TypeRef::Ty(ty) => {
                    let (_, def) = tcx.adt_of(ty).expect("an enum");
                    (def.home, &def.kind)
                }
                TypeRef::Template(t) => (tcx.template(t).home, &tcx.template(t).kind),
            };
            home.is_none_or(|home| self.can_use(home) && self.is_below(home.package))
                && kind.variants().iter().any(|v| v.sym == sym)
        };
        self.packages
            .iter()
            .any(|names| names.enums.iter().any(has))
    }

    fn is_enum(&self, ty: Ty) -> bool {
        self.t.tcx.adt_of(ty).is_some_and(|(_, def)| def.is_enum())
    }

    /// If the expected type is an enum with a variant called `sym`, that
    /// enum and the variant's index: an unqualified `V` or `V(args)`.
    fn expected_variant(&self, expected: Option<Ty>, sym: Symbol) -> Option<(Ty, u32)> {
        let ty = expected?;
        let (_, def) = self.t.tcx.adt_of(ty)?;
        def.variant_index(sym).map(|vi| (ty, vi as u32))
    }

    /// `Enum.name` (`args` is `None`) or `Enum.name(args)`.
    pub(crate) fn qualified_variant(
        &mut self,
        e: ExprId,
        owner: TypeRef,
        name: Ident,
        args: Option<&[ExprId]>,
        expected: Option<Ty>,
    ) -> Ty {
        let ty = self.decl_ty(owner);
        let def = self.t.tcx.adt_of(ty).unwrap().1;
        if let Some(which) = def.builtin {
            let variant = self.name(name.sym).to_string();
            if let Some(args) = args {
                self.check_args_only(args);
            }
            let msg = format!(
                "the variants of `{}` are written without its name",
                which.name()
            );
            self.err(
                Diagnostic::error("E0234", msg)
                    .primary(self.span(e), "")
                    .hint(format!(
                        "write just `{variant}`, and give the value a type, e.g. with `let`"
                    )),
            );
            return Ty::ERROR;
        }
        let Some(vi) = def.variant_index(name.sym) else {
            let msg = format!(
                "no variant named `{}` in enum `{}`",
                self.name(name.sym),
                self.t.tcx.adt_name(def)
            );
            if let Some(args) = args {
                self.check_args_only(args);
            }
            let d = Diagnostic::error("E0234", msg).primary(name.span, "unknown variant");
            self.err(self.similar_name_hint(d, name.sym, self.variant_names(ty)));
            return Ty::ERROR;
        };
        self.variant_ctor(e, owner, vi as u32, args, name.span, expected)
    }

    /// Checks the construction of variant `vi` of enum `owner`, with `args`
    /// if it was written as a call. `span` points at the variant name.
    pub(crate) fn variant_ctor(
        &mut self,
        e: ExprId,
        owner: TypeRef,
        vi: u32,
        args: Option<&[ExprId]>,
        span: Span,
        expected: Option<Ty>,
    ) -> Ty {
        let ty = self.decl_ty(owner);
        let def = self.t.tcx.adt_of(ty).unwrap().1;
        let what = self.t.tcx.variant_path(def, vi);
        let params: Vec<Ty> = def.variants()[vi as usize]
            .fields
            .iter()
            .map(|f| f.ty)
            .collect();
        match args {
            None if !params.is_empty() => {
                let msg = format!("variant `{what}` has fields, so it must be called");
                let hint = format!("pass the field values: `{what}(...)`");
                self.err(
                    Diagnostic::error("E0235", msg)
                        .primary(span, "missing field values")
                        .hint(hint),
                );
                return Ty::ERROR;
            }
            Some(args) if params.is_empty() => {
                self.check_args_only(args);
                let msg = format!("variant `{what}` has no fields");
                let hint = format!("write it without parentheses: `{what}`");
                self.err(
                    Diagnostic::error("E0235", msg)
                        .primary(span, "called with arguments")
                        .hint(hint),
                );
                return Ty::ERROR;
            }
            Some(_) | None => {}
        }
        let args = args.unwrap_or(&[]);
        let what = format!("variant `{what}`");
        let ty = match owner {
            TypeRef::Ty(ty) => {
                self.check_call_args(e, &what, &params, args);
                ty
            }
            TypeRef::Template(t) => {
                let broken = !self.check_arg_count(e, &what, &params, args);
                let variant = &self.t.tcx.template(t).kind.variants()[vi as usize].name;
                let call = if params.is_empty() { "" } else { "(..)" };
                let example = format!("{}.{variant}{call}", self.type_example(t));
                let site = Site {
                    e,
                    span,
                    what: format!("type `{}`", self.decl_name(owner)),
                    example: Some(example),
                    generics: self.t.tcx.template(t).params.clone(),
                    from_impl: 0,
                    known: vec![],
                    operands: args.iter().copied().zip(params.iter().copied()).collect(),
                    ret: ty,
                    broken,
                };
                let type_args = self.infer(site, expected);
                for &extra in args.iter().skip(params.len()) {
                    self.expr(extra);
                }
                match type_args {
                    Some(type_args) => self.t.tcx.instance(t, type_args),
                    None => return Ty::ERROR,
                }
            }
        };
        self.t.variant.insert(e, (ty, vi));
        ty
    }

    fn builtin_call(&mut self, call: ExprId, b: Builtin, sym: Symbol, args: &[ExprId]) -> Ty {
        let ret = match b {
            Builtin::Print | Builtin::Println | Builtin::Eprintln => Ty::UNIT,
            Builtin::Format => Ty::STRING,
            Builtin::Panic => Ty::NEVER,
            Builtin::ReadLine | Builtin::ReadFile => return self.io_call(call, b, args),
            Builtin::Chan => unreachable!("checked by `chan_call`"),
            Builtin::Assert => {
                self.check_call_args(call, "function `assert`", &[Ty::BOOL], args);
                return Ty::UNIT;
            }
            Builtin::AssertEq => {
                self.assert_eq_call(call, args);
                return Ty::UNIT;
            }
        };
        let call_span = self.span(call);
        let fname = self.name(sym).to_string();
        let lit = args.first().and_then(|a| match &self.m.expr(*a).kind {
            ExprKind::Str(s) => Some(s.clone()),
            _ => None,
        });
        let Some(lit) = lit else {
            self.check_args_only(args);
            let d = Diagnostic::error(
                "E0215",
                format!("the first argument to `{fname}` must be a string literal"),
            )
            .primary(call_span, "");
            let d = match args.first() {
                Some(a) if self.t.ty(*a) == Ty::STRING && b == Builtin::Panic => d.hint(
                    "the message is written in place; a `String` goes in through a placeholder: `panic(\"{}\", s)`",
                ),
                Some(a) if self.t.ty(*a) == Ty::STRING && b == Builtin::Format => d.hint(
                    "the format string is written in place; a `String` goes in through a placeholder: `format(\"{}\", s)`",
                ),
                Some(a) if self.t.ty(*a) == Ty::STRING => d.hint(format!(
                    "the format string is written in place; print a `String` through a placeholder: `{fname}(\"{{}}\", s)`"
                )),
                _ => d,
            };
            self.err(d);
            return ret;
        };
        self.t.expr_ty[args[0].0 as usize] = Ty::UNIT;
        let fmt_span = self.span(args[0]);
        if b == Builtin::Panic && args.len() == 1 {
            // Not a format string: `panic("bad {")` was always allowed.
            self.t.fmt.insert(call, vec![FmtPiece::Lit(lit)]);
            return ret;
        }
        let pieces = match parse_format(&lit) {
            Ok(p) => p,
            Err(msg) => {
                self.check_args_only(&args[1..]);
                self.err(
                    Diagnostic::error("E0216", format!("invalid format string: {msg}"))
                        .primary(fmt_span, ""),
                );
                return ret;
            }
        };
        let placeholders: Vec<bool> = pieces
            .iter()
            .filter_map(|p| match p {
                FmtPiece::Arg { debug } => Some(*debug),
                FmtPiece::Lit(_) => None,
            })
            .collect();
        if placeholders.len() != args.len() - 1 {
            self.err(
                Diagnostic::error(
                    "E0217",
                    format!(
                        "format string has {} placeholder(s) but {} argument(s) were supplied",
                        placeholders.len(),
                        args.len() - 1
                    ),
                )
                .primary(call_span, ""),
            );
        }
        for (i, a) in args[1..].iter().enumerate() {
            let ty = self.expr(*a);
            // Lowering borrows a printed element of a vector where it is,
            // so that a bad index panics at the indexing expression: that
            // needs the type `&T`.
            if !self.t.tcx.is_copy(ty) {
                self.t.tcx.intern(TyKind::Ref(false, ty));
            }
            let debug = placeholders.get(i).copied().unwrap_or(true);
            if !debug && !self.displayable(ty) && !self.t.tcx.has_error(ty) {
                let span = self.span(*a);
                let msg = format!("`{}` cannot be formatted with `{{}}`", self.ty_name(ty));
                let d = Diagnostic::error("E0218", msg)
                    .primary(span, "")
                    .hint("use `{:?}` for debug output");
                let d = match self.t.tcx.find_impl(Bound::Display, ty) {
                    // Of what the value points to, only that matters.
                    Err(missing) => self.missing_note(d, self.t.tcx.auto_deref(ty), missing),
                    Ok(_) => d,
                };
                self.err(self.with_bound_hint(d, ty, Bound::Display));
            }
        }
        self.t.fmt.insert(call, pieces);
        ret
    }

    /// `assert_eq(a, b)`: two values that `a == b` could compare.
    fn assert_eq_call(&mut self, call: ExprId, args: &[ExprId]) {
        let &[a, b] = args else {
            // The number is wrong; there are no types to compare with.
            self.check_arg_count(call, "function `assert_eq`", &[Ty::ERROR; 2], args);
            self.check_args_only(args);
            return;
        };
        let ty = self.same_type_operands(call, BinOp::Eq, a, b, None);
        self.intern_operand_ref(ty);
    }

    /// `read_line()` or `read_file(path)`, which are called like
    /// functions declared as `fn read_line() -> Option[String]` and
    /// `fn read_file(path: &String) -> Result[String, String]`.
    fn io_call(&mut self, call: ExprId, b: Builtin, args: &[ExprId]) -> Ty {
        let (what, params, ret) = match b {
            Builtin::ReadLine => ("read_line", vec![], self.t.tcx.option(Ty::STRING)),
            _ => {
                let path = self.t.tcx.intern(TyKind::Ref(false, Ty::STRING));
                let ret = self.t.tcx.result(Ty::STRING, Ty::STRING);
                ("read_file", vec![path], ret)
            }
        };
        self.check_call_args(call, &format!("function `{what}`"), &params, args);
        ret
    }

    /// Whether `{}` can print a value of type `ty`, or needn't: it is never
    /// made, or an error is reported already.
    fn displayable(&self, ty: Ty) -> bool {
        matches!(self.t.tcx.auto_deref(ty), Ty::NEVER | Ty::ERROR)
            || self.t.tcx.satisfies(ty, Bound::Display)
    }
}
