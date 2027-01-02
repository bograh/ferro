//! `Vec[T]`: vector literals, `Vec.new()`, indexing and the methods of
//! vectors.
//!
//! Like `Option`, a vector's element type is inferred only locally:
//! `vec[1, 2]` holds what its elements are, and `vec[]` and `Vec.new()`
//! need an expected type from their context (E0237). Every method borrows
//! its receiver, through any references and boxes, like a user method with
//! `&self` or `&mut self`, so the ownership and aliasing rules apply to it
//! unchanged. `v[i]` is a place, like a field.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{Bound, MethodRes, Ty, TyKind, VecFn, VecMethod};

/// The methods of `Vec`, for hints.
const VEC_METHODS: &str = "`len`, `is_empty`, `push`, `pop`, `insert`, `remove`, `swap`, `clear`, `contains`, `map`, `filter`, `retain`, `sort_by` and `clone`";

impl Checker<'_> {
    /// `vec[a, b, ...]`. The element type is the expected one, if a `Vec`
    /// is expected; otherwise the elements must agree, like the branches
    /// of an `if`. An empty literal needs an expected type (E0237).
    pub(crate) fn vec_lit(&mut self, e: ExprId, elems: &[ExprId], expected: Option<Ty>) -> Ty {
        if let Some(elem) = expected.and_then(|t| self.t.tcx.vec_elem(t)) {
            for &el in elems {
                self.expect(el, elem);
            }
            return self.t.tcx.intern(TyKind::Vec(elem));
        }
        if elems.is_empty() {
            let span = self.span(e);
            self.unknown_vec(expected, span, "`let v: Vec[int] = vec[]`");
            return Ty::ERROR;
        }
        let mut elem = Ty::NEVER;
        for &el in elems {
            let hint = (elem != Ty::NEVER).then_some(elem);
            let ty = self.expr_with(el, hint);
            let span = self.span(el);
            elem = self.join(elem, ty, span);
        }
        match elem {
            // `vec[return 1]` never makes a vector.
            Ty::NEVER | Ty::ERROR => elem,
            _ => self.t.tcx.intern(TyKind::Vec(elem)),
        }
    }

    /// Reports a vector whose element type can't be known: E0202 if the
    /// context expects another type, E0237 if it expects none. `example`
    /// shows an annotation that would help.
    fn unknown_vec(&mut self, expected: Option<Ty>, span: Span, example: &str) {
        match expected {
            Some(Ty::ERROR) => {}
            Some(t) if t != Ty::NEVER => {
                let msg = format!("expected `{}`, found `Vec[_]`", self.ty_name(t));
                self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
            }
            _ => self.err(
                Diagnostic::error("E0237", "type annotations needed")
                    .primary(span, "can't tell what this vector holds")
                    .hint(format!("give the value a type, e.g. {example}")),
            ),
        }
    }

    /// `Vec.name(args)`. Only `Vec.new()` exists; it takes its type from
    /// the context, like `None`.
    pub(crate) fn vec_assoc_call(
        &mut self,
        e: ExprId,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        let method = self.name(name.sym).to_string();
        // The type is the expected one, or the `Vec[int]` of
        // `Vec[int].new()`.
        if method != "new" {
            self.check_args_only(args);
            let msg = format!("no associated function named `{method}` found for type `Vec`");
            self.err(
                Diagnostic::error("E0225", msg)
                    .primary(name.span, "not found")
                    .hint("`Vec` has `Vec.new()`, which makes an empty vector; `vec[a, b]` makes one with elements"),
            );
            return Ty::ERROR;
        }
        self.check_call_args(e, "function `Vec.new`", &[], args);
        match expected.filter(|t| self.t.tcx.vec_elem(*t).is_some()) {
            Some(ty) => {
                self.t.method.insert(e, MethodRes::VecNew);
                ty
            }
            None => {
                let span = self.span(e);
                self.unknown_vec(expected, span, "`let v: Vec[int] = Vec.new()`");
                Ty::ERROR
            }
        }
    }

    /// `base[index]`: an element of the vector `base`, reached through any
    /// references and boxes. The index is an `int`.
    /// `expected` counts for `id[int]`, a function with its type arguments.
    pub(crate) fn index_expr(
        &mut self,
        e: ExprId,
        base: ExprId,
        index: ExprId,
        expected: Option<Ty>,
    ) -> Ty {
        if let Some((name, items)) = self.bracketed(e)
            && items.iter().all(|&i| self.looks_like_type(i))
        {
            return self.bracketed_value(e, name, &items, expected);
        }
        let base_ty = self.expr(base);
        let vec_ty = self.t.tcx.auto_deref(base_ty);
        let index_ty = self.expr_with(index, Some(Ty::I64));
        if !matches!(index_ty, Ty::I64 | Ty::ERROR | Ty::NEVER) {
            let msg = format!("expected `int`, found `{}`", self.ty_name(index_ty));
            let d = Diagnostic::error("E0202", "mismatched types").primary(self.span(index), msg);
            let d = if self.t.tcx.is_int(index_ty) {
                d.hint("an index is an `int`; convert other integers with `.as_int()`")
            } else {
                d.note("an index is an `int`")
            };
            self.err(d);
        }
        if matches!(vec_ty, Ty::ERROR | Ty::NEVER) {
            return vec_ty;
        }
        if let Some(elem) = self.t.tcx.vec_elem(vec_ty) {
            return elem;
        }
        let msg = format!(
            "cannot index into a value of type `{}`",
            self.ty_name(base_ty)
        );
        let d = Diagnostic::error("E0219", msg).primary(self.span(e), "`[]` needs a `Vec`");
        let d = if vec_ty == Ty::STRING {
            d.hint("a `String` can't be indexed; to get its characters, use `.chars()`")
        } else {
            d.hint("only `Vec[T]` values can be indexed")
        };
        self.err(d);
        Ty::ERROR
    }

    /// `recv.name(args)` on the vector type `vec_ty`, reached through any
    /// references and boxes.
    pub(crate) fn vec_method(
        &mut self,
        e: ExprId,
        recv: ExprId,
        vec_ty: Ty,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        let method = self.name(name.sym).to_string();
        if let Some(m) = VecFn::named(&method) {
            return self.vec_fn(e, recv, vec_ty, m, args, expected);
        }
        let Some(m) = VecMethod::named(&method) else {
            self.check_args_only(args);
            let msg = format!(
                "no method named `{method}` found for type `{}`",
                self.ty_name(vec_ty)
            );
            let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
            let names = VecMethod::ALL.iter().map(|m| m.name());
            let names = names.chain(VecFn::ALL.iter().map(|m| m.name()));
            let d = self.similar_name_hint(d, name.sym, names.chain(["clone"]));
            self.err(d.hint(format!("a `Vec` has {VEC_METHODS}")));
            return Ty::ERROR;
        };
        let elem = self.t.tcx.vec_elem(vec_ty).expect("a vector type");
        let (params, ret) = self.vec_sig(m, vec_ty);
        if m == VecMethod::Contains && !self.operator_applies(BinOp::Eq, elem) {
            // The argument still gets its expected type, so `&None` isn't
            // reported as well.
            self.check_call_args(e, &format!("method `{method}`"), &params, args);
            let msg = format!(
                "`contains` needs elements that can be compared with `==`, which `{}` can't",
                self.ty_name(elem)
            );
            let d = Diagnostic::error("E0219", msg)
                .primary(name.span, format!("this is a `{}`", self.ty_name(vec_ty)));
            self.err(self.without_op(d, elem, Bound::Eq));
            return Ty::BOOL;
        }
        if m.receiver() == ReceiverKind::RefMut {
            self.check_mut_borrow(recv, Some(vec_ty));
        }
        self.check_call_args(e, &format!("method `{method}`"), &params, args);
        self.t.method.insert(e, MethodRes::Vec(m));
        ret
    }

    /// The call `e` of the method `m`, which takes a function, on the vector
    /// type `vec_ty`. `expected` is only a hint.
    fn vec_fn(
        &mut self,
        e: ExprId,
        recv: ExprId,
        vec_ty: Ty,
        m: VecFn,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        self.t.method.insert(e, MethodRes::VecFn(m));
        let what = format!("method `{}`", m.name());
        // The count is all that matters of the parameters.
        if !self.check_arg_count(e, &what, &[vec_ty], args) {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        if m.receiver() == ReceiverKind::RefMut {
            self.check_mut_borrow(recv, Some(vec_ty));
        }
        let tcx = &mut self.t.tcx;
        // For lowering to find.
        tcx.intern(TyKind::Ref(m.receiver() == ReceiverKind::RefMut, vec_ty));
        let elem = tcx.vec_elem(vec_ty).expect("a vector type");
        // In generic code this is decided for all types at once: the
        // function gets a `&T`, also where `T` is an `int`.
        let param = match tcx.is_copy(elem) {
            true => elem,
            false => tcx.intern(TyKind::Ref(false, elem)),
        };
        let ret = match m {
            VecFn::Map => expected
                .and_then(|ty| tcx.vec_elem(ty))
                .unwrap_or(Ty::ERROR),
            VecFn::Filter | VecFn::Retain | VecFn::SortBy => Ty::BOOL,
        };
        let Some(f) = self.callback(args[0], vec![param; m.arity()], ret, false) else {
            return Ty::ERROR;
        };
        if self.t.ty(args[0]) == Ty::NEVER {
            return Ty::NEVER;
        }
        match m {
            VecFn::Map => self.t.tcx.intern(TyKind::Vec(f.ret)),
            VecFn::Filter => vec_ty,
            VecFn::Retain | VecFn::SortBy => Ty::UNIT,
        }
    }

    /// The parameter types of method `m` of `vec_ty` after the receiver,
    /// and its return type. The receiver's reference type is made too,
    /// for lowering to find.
    pub(crate) fn vec_sig(&mut self, m: VecMethod, vec_ty: Ty) -> (Vec<Ty>, Ty) {
        let tcx = &mut self.t.tcx;
        tcx.intern(TyKind::Ref(m.receiver() == ReceiverKind::RefMut, vec_ty));
        let elem = tcx.vec_elem(vec_ty).expect("a vector type");
        match m {
            VecMethod::Len => (vec![], Ty::I64),
            VecMethod::IsEmpty => (vec![], Ty::BOOL),
            VecMethod::Push => (vec![elem], Ty::UNIT),
            VecMethod::Pop => (vec![], tcx.option(elem)),
            VecMethod::Insert => (vec![Ty::I64, elem], Ty::UNIT),
            VecMethod::Remove => (vec![Ty::I64], elem),
            VecMethod::Swap => (vec![Ty::I64, Ty::I64], Ty::UNIT),
            VecMethod::Clear | VecMethod::Reverse => (vec![], Ty::UNIT),
            VecMethod::Contains => (vec![tcx.intern(TyKind::Ref(false, elem))], Ty::BOOL),
        }
    }
}
