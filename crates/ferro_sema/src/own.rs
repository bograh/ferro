//! Ownership rules that need only the AST and its types:
//!
//! - where references may appear (E0310). References live only in
//!   parameters, in the bindings of `match`, `if let` and `while let`, and
//!   in `for` loop variables, so no reference outlives the call, match or
//!   loop it was made for, and no lifetimes are needed;
//! - what may be moved (E0305, E0306, E0307, E0312). Only whole variables are
//!   moved, so the flow-sensitive check in `ferro_borrowck` (E0301) only
//!   has to track whole variables;
//! - aliasing (E0303, E0304), in the `alias` submodule.
//!
//! A borrowed function, `&fn(..)`, counts as a reference in all of them.

pub(crate) mod alias;

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::{Checker, Generic};
use crate::expr::PlaceMut;
use crate::{
    ArgUse, BuiltinEnum, Capture, CaptureBy, ClosureMode, LocalId, MethodRes, MutexFn, RcFn, Res,
    Ty, TyKind,
};

/// Where a type is written, for the E0310 checks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypePos {
    Param,
    Return,
    Field,
    Let,
    /// A type argument in an expression: the `A` of `f[A](x)`.
    Arg,
}

const ESCAPE_HINT: &str =
    "references can only be parameters; return and store values, not references to them";

const FN_ESCAPE_HINT: &str = "a borrowed function can only be a parameter; a function that is stored or returned is owned: `fn(..)`";

const REF_TO_REF: &str = "a reference can't point to another reference";

impl Checker<'_> {
    /// Resolves a type written at `pos`. A reference type is allowed only
    /// as the whole type of a parameter; anywhere else it is E0310, and the
    /// type becomes the error type so its uses don't report again.
    pub(crate) fn resolve_type_at(&mut self, t: &TypeExpr, pos: TypePos) -> Ty {
        let ty = match pos {
            TypePos::Return => self.resolve_result_type(t),
            _ => self.resolve_type(t),
        };
        let ok = match (&t.kind, pos) {
            (TypeExprKind::Ref(_, inner), TypePos::Param) => {
                self.reject_ref_types(inner, REF_TO_REF)
            }
            (_, TypePos::Param) => self.reject_ref_types(t, ""),
            (_, TypePos::Return) => self.reject_ref_types(t, "a function can't return a reference"),
            (_, TypePos::Field) => self.reject_ref_types(t, "a field can't hold a reference"),
            (_, TypePos::Let) => self.reject_ref_types(t, "a variable can't hold a reference"),
            (_, TypePos::Arg) => self.reject_ref_types(t, "a type argument can't be a reference"),
        };
        if ok { ty } else { Ty::ERROR }
    }

    /// Reports E0310 for every outermost reference type in `t`, with
    /// message `what` (references inside tuples get their own message).
    /// Returns true if there were none.
    fn reject_ref_types(&mut self, t: &TypeExpr, what: &str) -> bool {
        match &t.kind {
            TypeExprKind::Ref(_, inner) => {
                let hint = match inner.kind {
                    TypeExprKind::Fn { .. } => FN_ESCAPE_HINT,
                    _ => ESCAPE_HINT,
                };
                self.err(
                    Diagnostic::error("E0310", what.to_string())
                        .primary(t.span, "reference type not allowed here")
                        .hint(hint),
                );
                false
            }
            // Its parameters are parameters, and may be references.
            TypeExprKind::Fn { params, ret, .. } => {
                let mut ok = true;
                for p in params {
                    ok &= match &p.kind {
                        TypeExprKind::Ref(_, inner) => self.reject_ref_types(inner, REF_TO_REF),
                        _ => self.reject_ref_types(p, ""),
                    };
                }
                if let Some(ret) = ret {
                    ok &= self.reject_ref_types(ret, "a function can't return a reference");
                }
                ok
            }
            TypeExprKind::Tuple(elems) => {
                let mut ok = true;
                for e in elems {
                    ok &= self.reject_ref_types(e, "a tuple can't hold a reference");
                }
                ok
            }
            TypeExprKind::Generic(name, args) => {
                let what = match self.generic_named(name.name.sym) {
                    Some(g) if name.package.is_none() => {
                        format!("{} can't hold a reference", g.a_value())
                    }
                    _ => "a type argument can't be a reference".to_string(),
                };
                let mut ok = true;
                for a in args {
                    ok &= self.reject_ref_types(a, &what);
                }
                ok
            }
            TypeExprKind::Named(_)
            | TypeExprKind::Unit
            | TypeExprKind::Dyn(_)
            | TypeExprKind::Never => true,
        }
    }

    /// Reports references that could outlive the call, match or loop
    /// they were made for (E0310): `&`/`&mut` anywhere but a call
    /// argument, the scrutinee of `match`, `if let` or `while let`, or the
    /// target of a `for` loop, and tuples, `let`/`var` variables and type
    /// arguments that would hold a reference.
    pub(crate) fn check_ref_escapes(&mut self, body: &Block) {
        self.escapes_in_block(body);
        // The walk visits every expression, so nothing should be left. A
        // reference that got away here would be a dangling one.
        let mut left: Vec<_> = self.ref_args.drain().collect();
        left.sort_by_key(|(e, _)| *e);
        for (_, arg) in left {
            self.ref_arg_error(arg);
        }
    }

    /// Returns true if it reported an error.
    fn escapes_in_block(&mut self, b: &Block) -> bool {
        let mut reported = false;
        for stmt in &b.stmts {
            reported |= match stmt {
                Stmt::Let { pat, init, .. } => {
                    // One error per statement: `let y = &x` is reported at
                    // the `&`, not again at `y`.
                    self.escapes_in(*init, false) || self.ref_bindings(*pat)
                }
                Stmt::Expr(e) => self.escapes_in(*e, false),
            };
        }
        if let Some(tail) = b.tail {
            reported |= self.escapes_in(tail, false);
        }
        reported
    }

    /// Checks `e`; `allowed` says whether `e` may be a `&`/`&mut`
    /// expression. Returns true if it reported an error.
    fn escapes_in(&mut self, e: ExprId, allowed: bool) -> bool {
        // References in `Stack[&T]` were reported when it was resolved.
        if self.type_exprs.contains(&e) {
            return false;
        }
        // Nor is there a value in the parts of `id[int]` or `Shape.area`.
        let reported = !self.t.fn_values.contains_key(&e) && self.escapes_in_parts(e, allowed);
        match self.ref_args.remove(&e) {
            // An error inside `e` is about the same reference: `id(Some(r))`.
            Some(arg) if !reported => {
                self.ref_arg_error(arg);
                true
            }
            _ => reported,
        }
    }

    /// E0310 for `&mut {r}`, where `r` is a reference. Through it, the
    /// reference could be exchanged for one to a value that is dropped
    /// earlier, or be copied, so that two `&mut` lead to one value. The
    /// borrow rules follow values, not references to references.
    /// (`&mut r` is E0302: no variable that holds a reference is mutable.)
    fn mut_ref_to_ref(&mut self, a: ExprId) -> bool {
        let ty = self.t.ty(a);
        // `&mut {f}` was reported when its type was found.
        let borrowed_fn = self.t.tcx.fn_ty(ty).is_some_and(|f| f.borrowed);
        if self.is_place_form(a) || borrowed_fn || !self.t.tcx.contains_ref(ty) {
            return false;
        }
        let label = format!("this is a `{}` already", self.ty_name(ty));
        let span = self.span(a);
        self.err(
            Diagnostic::error("E0310", "a `&mut` can't point to a reference")
                .primary(span, label)
                .hint("use the reference itself, without `&mut`"),
        );
        true
    }

    /// E0310 for `&f` and `&mut f`, where `f` is a borrowed function (its
    /// type is `ty`): it is a reference too, and through a reference to it
    /// another function could take its place.
    pub(crate) fn ref_to_borrowed_fn(&mut self, f: ExprId, ty: Ty) {
        let label = format!("this is a `{}` already", self.ty_name(ty));
        self.err(
            Diagnostic::error("E0310", "a reference can't point to a borrowed function")
                .primary(self.span(f), label)
                .hint("a borrowed function is used and passed on as it is, without `&`"),
        );
    }

    fn escapes_in_parts(&mut self, e: ExprId, allowed: bool) -> bool {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::Error => false,
            ExprKind::Ref(mutable, a) => {
                if *mutable && self.mut_ref_to_ref(*a) {
                    return true;
                }
                let here = !allowed;
                if here {
                    self.err(
                        Diagnostic::error("E0310", "a reference can't be created here")
                            .primary(span, "only allowed as a call argument, a `match` scrutinee or a `for` loop's target")
                            .hint("pass `&x` or `&mut x` straight to a function or method, match on it with `match`, `if let` or `while let`, or loop over it with `for`"),
                    );
                }
                self.escapes_in(*a, false) || here
            }
            // One that borrows is a reference to what it captured.
            ExprKind::Closure(c) => {
                let here = !allowed && self.t.tcx.contains_ref(self.t.ty(e));
                if here {
                    self.err(
                        Diagnostic::error("E0310", "a closure that borrows can't be created here")
                            .primary(span, "only allowed as a call argument")
                            .hint("pass the closure straight to the function that takes a `&fn(..)` or `&mut fn(..)`"),
                    );
                }
                self.escapes_in(c.body, false) || here
            }
            ExprKind::Unary(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _)
            | ExprKind::Try(a)
            | ExprKind::Go(a) => self.escapes_in(*a, false),
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
                self.escapes_in(*a, false) | self.escapes_in(*b, false)
            }
            ExprKind::Call(_, args) if self.builtin_variant(e).is_some() => {
                self.escapes_in_payload(e, args)
            }
            ExprKind::Call(callee, args) => {
                let res = self.t.call_res(self.m, e, *callee);
                // A callee without a type wasn't checked: the call is
                // reported already, and a `&` in it isn't reported too.
                let callee = res.operand().filter(|&f| self.t.ty(f) != Ty::ERROR);
                self.escapes_in_all(args, res.args().allows_refs())
                    | callee.is_some_and(|f| self.escapes_in(f, false))
            }
            ExprKind::MethodCall(recv, _, args) => {
                let how = self.method_args(e);
                if let Some(msg) = self.heap_owner(e) {
                    return self.escapes_in_elems(args, msg, "this");
                }
                self.escapes_in(*recv, false) | self.escapes_in_all(args, how.allows_refs())
            }
            ExprKind::Tuple(elems) => {
                self.escapes_in_elems(elems, "a tuple can't hold a reference", "this element")
            }
            ExprKind::VecLit(elems) => {
                self.escapes_in_elems(elems, "a `Vec` can't hold a reference", "this element")
            }
            ExprKind::StructLit(_, fields) => fields
                .iter()
                .fold(false, |r, f| self.escapes_in(f.value, false) | r),
            ExprKind::If(cond, then, els) => {
                self.escapes_in(*cond, false)
                    | self.escapes_in_block(then)
                    | els.is_some_and(|e| self.escapes_in(e, false))
            }
            ExprKind::IfLet(_, scrut, then, els) => {
                self.escapes_in(*scrut, true)
                    | self.escapes_in_block(then)
                    | els.is_some_and(|e| self.escapes_in(e, false))
            }
            ExprKind::WhileLet(_, scrut, body) => {
                self.escapes_in(*scrut, true) | self.escapes_in_block(body)
            }
            ExprKind::For(_, target, body) => {
                let target = match target {
                    ForTarget::Range(lo, hi, _) => {
                        self.escapes_in(*lo, false) | self.escapes_in(*hi, false)
                    }
                    ForTarget::Expr(t) => self.escapes_in(*t, true),
                };
                target | self.escapes_in_block(body)
            }
            ExprKind::Match(scrut, arms) => {
                let mut reported = self.escapes_in(*scrut, true);
                for arm in arms {
                    if let Some(g) = arm.guard {
                        reported |= self.escapes_in(g, false);
                    }
                    reported |= self.escapes_in(arm.body, false);
                }
                reported
            }
            ExprKind::Select(arms) => arms.iter().fold(false, |r, arm| {
                let head = arm.kind.head().is_some_and(|h| self.escapes_in(h, false));
                head | self.escapes_in(arm.body, false) | r
            }),
            ExprKind::While(cond, body) => {
                self.escapes_in(*cond, false) | self.escapes_in_block(body)
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.escapes_in_block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                v.is_some_and(|v| self.escapes_in(v, false))
            }
        }
    }

    /// How the method call `e` takes its arguments.
    fn method_args(&self, e: ExprId) -> ArgUse {
        if self.t.variant.contains_key(&e) {
            return ArgUse::Owned;
        }
        match self.t.method.get(&e) {
            Some(res) => res.args(),
            // A call that didn't resolve (`std.mem.forget`) is reported
            // already; its `&` arguments aren't reported again.
            None => ArgUse::Params,
        }
    }

    /// If the method call `e` moves its argument to the heap (`Box.new(x)`,
    /// `Rc.new(x)`) or drops it (`std.mem.drop(x)`), the message of E0310
    /// for an argument that holds a reference.
    fn heap_owner(&self, e: ExprId) -> Option<&'static str> {
        match self.t.method.get(&e)? {
            MethodRes::BoxNew => Some("a `Box` can't hold a reference"),
            MethodRes::Rc(RcFn::New) => Some("an `Rc` can't hold a reference"),
            MethodRes::Mutex(MutexFn::New) => Some("a `Mutex` can't hold a reference"),
            // Dropping a reference does nothing: it is a mistake.
            MethodRes::MemDrop => Some("`std.mem.drop` takes a value, not a reference"),
            MethodRes::Rc(RcFn::TryUnwrap | RcFn::PtrEq | RcFn::Count)
            | MethodRes::Cast(_)
            | MethodRes::Method(_)
            | MethodRes::Assoc(_)
            | MethodRes::Field { .. }
            | MethodRes::Op(..)
            | MethodRes::OpFn(..)
            | MethodRes::Clone
            | MethodRes::BoxInner
            | MethodRes::MemSwap
            | MethodRes::MemReplace
            | MethodRes::MemTake
            | MethodRes::TaskJoin
            | MethodRes::Time(_)
            | MethodRes::Process(_)
            | MethodRes::StringNew
            | MethodRes::String(_)
            | MethodRes::VecNew
            | MethodRes::Vec(_)
            | MethodRes::IsVariant(_)
            | MethodRes::Unwrap
            | MethodRes::UnwrapOr
            | MethodRes::VariantToOption(_)
            | MethodRes::EnumFn(_)
            | MethodRes::VecFn(_)
            | MethodRes::Chan(_)
            | MethodRes::Mutex(MutexFn::IntoInner | MutexFn::Lock) => None,
        }
    }

    /// The built-in enum that the expression `e` builds a variant of
    /// (`Some(x)`, `Ok(x)`, `Err(x)`), if any.
    fn builtin_variant(&self, e: ExprId) -> Option<BuiltinEnum> {
        let &(ty, _) = self.t.variant.get(&e)?;
        self.t.tcx.builtin_enum_of(ty)
    }

    /// The argument of `Some`, `Ok` or `Err` (the expression `e`), which
    /// must not hold a reference, as a tuple element must not. `Some(r)`
    /// would make an `Option[&T]`. Returns true if it reported an error.
    fn escapes_in_payload(&mut self, e: ExprId, args: &[ExprId]) -> bool {
        let mut reported = false;
        for &a in args {
            if self.escapes_in(a, false) {
                reported = true;
            } else if self.t.tcx.contains_ref(self.t.ty(a)) {
                let which = self.builtin_variant(e).expect("a built-in variant");
                let msg = format!("{} can't hold a reference", Generic::of(which).a_value());
                let label = format!("this is a `{}`", self.ty_name(self.t.ty(a)));
                self.err(
                    Diagnostic::error("E0310", msg)
                        .primary(self.span(a), label)
                        .hint(ESCAPE_HINT),
                );
                reported = true;
            }
        }
        reported
    }

    /// The elements of a tuple or a vector literal, or the contents of a
    /// new `Box` or `Rc`, which must not hold references (E0310 with
    /// message `msg`, which calls each `one`). Returns true if it reported
    /// an error.
    fn escapes_in_elems(&mut self, elems: &[ExprId], msg: &str, one: &str) -> bool {
        let mut reported = false;
        for &el in elems {
            if self.escapes_in(el, false) {
                reported = true;
            } else if self.t.tcx.contains_ref(self.t.ty(el)) {
                let label = format!("{one} is a `{}`", self.ty_name(self.t.ty(el)));
                let span = self.span(el);
                self.err(
                    Diagnostic::error("E0310", msg.to_string())
                        .primary(span, label)
                        .hint(ESCAPE_HINT),
                );
                reported = true;
            }
        }
        reported
    }

    fn escapes_in_all(&mut self, es: &[ExprId], allowed: bool) -> bool {
        es.iter()
            .fold(false, |r, e| self.escapes_in(*e, allowed) | r)
    }

    /// E0310 for each variable bound by the `let` pattern `p` whose type
    /// holds a reference. Returns true if it reported an error.
    fn ref_bindings(&mut self, p: PatId) -> bool {
        let subs: Vec<PatId> = match &self.m.pat(p).kind {
            PatKind::Binding(name, _) => {
                let name = *name;
                let Some(&local) = self.t.pat_local.get(&p) else {
                    return false;
                };
                let ty = self.t.local(local).ty;
                if !self.t.tcx.contains_ref(ty) {
                    return false;
                }
                let label = format!(
                    "`{}` would have type `{}`",
                    self.name(name.sym),
                    self.ty_name(ty)
                );
                let d = Diagnostic::error("E0310", "a variable can't hold a reference")
                    .primary(name.span, label);
                self.err(d.hint(match self.t.tcx.kind(ty) {
                    TyKind::FnRef { .. } => {
                        "use the borrowed function where it is, or take an owned one, `fn(..)`"
                    }
                    _ => "use the reference where it is, or bind it in a `match` arm",
                }));
                return true;
            }
            PatKind::Tuple(elems) => elems.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
            // The alternatives bind the same variables.
            PatKind::Or(alts) => alts[..1].to_vec(),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
        };
        subs.into_iter()
            .fold(false, |r, s| self.ref_bindings(s) | r)
    }
}

impl Checker<'_> {
    /// Reports moves of anything but a whole variable: out of a reference
    /// (E0305), out of a field (E0306), of a match binding inside its arm's
    /// guard (E0307), and out of a type with a `drop` of its own (E0312).
    pub(crate) fn check_moves(&mut self, body: &Block) {
        MoveCheck {
            cx: self,
            guard: vec![],
            closures: vec![],
        }
        .block(body);
    }
}

/// Walks a function body and checks every expression in a *consuming*
/// position: one whose value is moved if it isn't Copy. That's every
/// position except `&` operands, field bases, indexed vectors, `&self`
/// receivers, `.clone()` receivers, `print` arguments, `for` targets
/// (which are borrowed), the operands of `+` and comparisons that aren't
/// Copy (strings and type parameters, and the right side of `+=`),
/// assignment targets and scrutinees (which move only if a pattern binds
/// by value).
struct MoveCheck<'c, 'a> {
    cx: &'c mut Checker<'a>,
    /// The bindings of the arms whose guards are being checked.
    guard: Vec<LocalId>,
    /// The closures around the code that is being checked, outermost first.
    closures: Vec<ClosureMode>,
}

impl MoveCheck<'_, '_> {
    fn block(&mut self, b: &Block) {
        for stmt in &b.stmts {
            match stmt {
                Stmt::Let { pat, init, .. } => {
                    if matches!(self.cx.m.pat(*pat).kind, PatKind::Binding(..))
                        && self.cx.t.pat_local.contains_key(pat)
                    {
                        self.consumed(*init);
                    } else {
                        // `let (a, b) = pair` takes `pair` apart like a
                        // one-arm `match`.
                        self.scrutinee(*init, &[*pat], true);
                    }
                }
                Stmt::Expr(e) => self.consumed(*e),
            }
        }
        if let Some(tail) = b.tail {
            self.consumed(tail);
        }
    }

    /// `e` is in a consuming position.
    fn consumed(&mut self, e: ExprId) {
        let ty = self.cx.t.ty(e);
        if !self.cx.t.tcx.is_copy(ty) {
            self.move_out(e, None, false);
        }
        // A `&mut` passed on as `&` only reads.
        let shared = self
            .cx
            .t
            .coercions
            .get(&e)
            .is_some_and(|c| self.cx.t.tcx.borrow_mutability(c.to) == Some(false));
        if !shared {
            self.mut_ref_out(e, None);
        }
        self.visit(e);
    }

    /// E0302 if `e` copies a `&mut` out from behind a `&` reference
    /// (`*q` for `q: &&mut T`): the copy would allow changing what the
    /// `&` reference only lets you read. For a scrutinee, `binding` is the
    /// pattern binding that gets the `&mut`.
    fn mut_ref_out(&mut self, e: ExprId, binding: Option<PatId>) {
        let ty = self.cx.t.ty(e);
        if self.cx.t.tcx.borrow_mutability(ty) != Some(true) || !self.cx.behind_shared(e) {
            return;
        }
        let text = self.cx.place_text(e);
        let msg = format!("cannot reborrow `{text}` as mutable, as it is behind a `&` reference");
        let d = Diagnostic::error("E0302", msg)
            .primary(
                self.cx.span(e),
                "copies a `&mut` out from behind a `&` reference",
            )
            .hint(self.cx.behind_ref_hint(e));
        let d = match binding {
            Some(b) => d.secondary(self.cx.m.pat(b).span, "this binding would be a `&mut`"),
            None => d,
        };
        self.cx.err(d);
    }

    /// Checks a move of the value of `e`, which isn't Copy. For a
    /// scrutinee, `binding` is the pattern binding that moves it, and
    /// `is_let` says whether the pattern is a `let`'s. Returns true if it
    /// reported an error.
    fn move_out(&mut self, e: ExprId, binding: Option<PatId>, is_let: bool) -> bool {
        // Matching on a reference binds references, but a `let` can't
        // hold one.
        let suggest_ref_match = binding.is_some() && !is_let;
        // A variant and a named function are made here.
        if self.cx.t.variant.contains_key(&e) || self.cx.t.fn_values.contains_key(&e) {
            return false;
        }
        let span = self.cx.span(e);
        let text = self.cx.place_text(e);
        let moved = self.cx.t.ty(e);
        let takes = self.cx.t.tcx.has_empty_value(moved);
        let ty = self.cx.ty_name(moved);
        let d = match &self.cx.m.expr(e).kind {
            ExprKind::Name(_) => match self.cx.t.res.get(&e) {
                Some(&Res::Local(l)) if self.leaves_closure(l) => {
                    let hint = if suggest_ref_match {
                        borrow_hint(&text, true)
                    } else if takes && self.cx.t.local(l).mutable {
                        format!(
                            "copy it with `{text}.clone()`, or {}",
                            swap_out(&format!("&mut {text}"), true)
                        )
                    } else {
                        format!("copy it with `{text}.clone()`")
                    };
                    moved_from_closure(&text)
                        .primary(span, format!("moves a `{ty}` that the closure holds"))
                        .hint(hint)
                }
                Some(Res::Local(l)) if self.guard.contains(l) => {
                    Diagnostic::error("E0307", format!("cannot move `{text}` in a match guard"))
                        .primary(span, format!("moves `{text}`, a `{ty}`"))
                        .note("if the guard fails, the value is still needed by the arms after it")
                        .hint(format!("borrow it instead: pass `&{text}`"))
                }
                Some(Res::Local(_) | Res::Fn(_) | Res::Builtin(_)) | None => return false,
            },
            ExprKind::Index(base, index) => {
                let can_change = !matches!(self.cx.place_mutability(e), PlaceMut::BehindRef(false));
                let hint = if suggest_ref_match || !can_change {
                    borrow_hint(&text, suggest_ref_match)
                } else {
                    format!(
                        "copy it with `{text}.clone()`, {}, or remove it from the vector with `{}.remove({})`",
                        swap_out(&format!("&mut {text}"), takes),
                        self.cx.base_text(*base),
                        self.cx.index_text(*index)
                    )
                };
                Diagnostic::error(
                    "E0306",
                    format!("cannot move out of `{text}`, an element of a vector"),
                )
                .primary(span, format!("moves a `{ty}` out of a vector"))
                .note("the element would leave a hole in the vector")
                .hint(hint)
            }
            ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) | ExprKind::Deref(base) => {
                // Then no pattern can take it apart either (E0312).
                let base_ty = self.cx.t.tcx.auto_deref(self.cx.t.ty(*base));
                let whole = self.cx.t.tcx.has_drop_impl(base_ty);
                if let Some(rc) = self.cx.around_rc(e) {
                    self.cx.move_out_of_rc(e, rc, suggest_ref_match)
                } else if self.through_ref(e) {
                    let msg = format!("cannot move out of `{text}`, which is behind a reference");
                    let behind_mut =
                        matches!(self.cx.place_mutability(e), PlaceMut::BehindRef(true));
                    let hint = if behind_mut && !suggest_ref_match {
                        replace_hint(&text, takes)
                    } else {
                        borrow_hint(&text, suggest_ref_match)
                    };
                    Diagnostic::error("E0305", msg)
                        .primary(span, format!("moves a `{ty}` out of a borrowed value"))
                        .hint(hint)
                } else if let ExprKind::Deref(base) = self.cx.m.expr(e).kind
                    && self.rooted_in_variable(e)
                {
                    let base_text = self.cx.place_text(base);
                    let msg = format!("cannot move `{text}` out of the box `{base_text}`");
                    let hint = if suggest_ref_match {
                        format!(
                            "match on `&{text}` to bind references instead, or on `Box.into_inner({base_text})` to take the value out"
                        )
                    } else {
                        format!(
                            "take the value out with `Box.into_inner({base_text})`, swap it out with `std.mem.replace(&mut {text}, new_value)`, or copy it with `({text}).clone()`"
                        )
                    };
                    Diagnostic::error("E0306", msg)
                        .primary(span, format!("moves a `{ty}` out of a box"))
                        .hint(hint)
                } else if !self.rooted_in_variable(e)
                    && matches!(self.cx.m.expr(e).kind, ExprKind::Deref(_))
                {
                    Diagnostic::error("E0306", "cannot move a value out of a temporary box")
                        .primary(span, format!("moves a `{ty}` out of a box"))
                        .hint("take the value out with `Box.into_inner(...)` instead of `*`")
                } else if !self.rooted_in_variable(e) {
                    let hint = match whole {
                        true => {
                            "store the value in a variable first, then swap the field out with `std.mem.replace`"
                        }
                        false => {
                            "store the value in a variable first, then take it apart with a pattern (`let` or `match`)"
                        }
                    };
                    Diagnostic::error("E0306", "cannot move a field out of a temporary value")
                        .primary(span, format!("moves a `{ty}` out of a field"))
                        .hint(hint)
                } else {
                    let base_text = self.cx.place_text(*base);
                    let msg = format!("cannot move `{text}` out of `{base_text}`");
                    let hint = if suggest_ref_match {
                        borrow_hint(&text, true)
                    } else if whole {
                        let swap = swap_out(&format!("&mut {text}"), takes);
                        format!("{swap}, or copy it with `{text}.clone()`")
                    } else {
                        format!(
                            "{}, copy it with `{text}.clone()`, or take `{base_text}` apart with a pattern (`let` or `match`)",
                            swap_out(&format!("&mut {text}"), takes)
                        )
                    };
                    Diagnostic::error("E0306", msg)
                        .primary(span, format!("moves a `{ty}` out of a field"))
                        .hint(hint)
                }
            }
            _ => return false,
        };
        let d = match binding {
            Some(b) => {
                let b_span = self.cx.m.pat(b).span;
                d.secondary(b_span, "this binding takes the value")
            }
            None => d,
        };
        // Following a hint must not lead straight into the next error.
        let d = if self.cx.t.tcx.dyn_of(moved).is_some() {
            let mut d = d;
            let msg = "call its methods where it is, or borrow it with";
            d.hints = vec![match text.contains("this value") {
                true => "keep the value in a variable, and call its methods there".to_string(),
                false => format!("{msg} `&{text}` in a call"),
            }];
            d.note("the size of a `dyn` value isn't known, so it can't leave its place")
        } else if self.cx.t.tcx.never_cloned(moved).is_some() && d.code != "E0307" {
            let mut d = d;
            d.hints = vec![match self.cx.place_mutability(e) {
                PlaceMut::BehindRef(false) => "use it where it is, or borrow it".to_string(),
                PlaceMut::NotPlace | PlaceMut::Local(_) | PlaceMut::BehindRef(true) => {
                    format!(
                        "use it where it is, or {}",
                        swap_out(&format!("&mut {text}"), takes)
                    )
                }
            }];
            d
        } else {
            self.cx.with_clone_help(d, moved)
        };
        self.cx.err(d);
        true
    }

    /// Whether the place `e` is part of a variable (`p.a.0`, `v[i]`),
    /// rather than of a temporary (`f().0`).
    fn rooted_in_variable(&self, e: ExprId) -> bool {
        match &self.cx.m.expr(e).kind {
            ExprKind::Field(base, _)
            | ExprKind::TupleField(base, _, _)
            | ExprKind::Deref(base)
            | ExprKind::Index(base, _) => self.rooted_in_variable(*base),
            ExprKind::Name(_) => !self.cx.t.variant.contains_key(&e),
            _ => false,
        }
    }

    /// Whether the place `e` is reached through a reference (`*r`, or a
    /// field reached by auto-deref). Boxes are owned, so going through
    /// one doesn't count. An `Rc` counts, but see `around_rc` for the
    /// message.
    fn through_ref(&self, e: ExprId) -> bool {
        match &self.cx.m.expr(e).kind {
            ExprKind::Field(base, _)
            | ExprKind::TupleField(base, _, _)
            | ExprKind::Index(base, _) => {
                let tcx = &self.cx.t.tcx;
                tcx.deref_mutability(self.cx.t.ty(*base)).is_some() || self.through_ref(*base)
            }
            ExprKind::Deref(base) => {
                let (tcx, ty) = (&self.cx.t.tcx, self.cx.t.ty(*base));
                tcx.pointee(ty).is_some() || tcx.rc_inner(ty).is_some() || self.through_ref(*base)
            }
            _ => false,
        }
    }

    /// The scrutinee of `match`, `if let`, `while let` or (`is_let`) a
    /// `let` pattern, matched against `pats`. It is moved if a pattern
    /// binds a value that isn't Copy.
    fn scrutinee(&mut self, scrut: ExprId, pats: &[PatId], is_let: bool) {
        let moving = pats
            .iter()
            .find_map(|p| self.cx.t.moving_binding(self.cx.m, *p));
        if let Some(binding) = moving
            && !self.move_out(scrut, Some(binding), is_let)
        {
            for &p in pats {
                self.taken_apart(scrut, p, is_let);
            }
        }
        if let Some(binding) = pats
            .iter()
            .find_map(|p| self.cx.t.mut_ref_binding(self.cx.m, *p))
        {
            self.mut_ref_out(scrut, Some(binding));
        }
        self.visit(scrut);
    }

    /// E0312 if the pattern `p`, matched against `scrut`, moves a part out
    /// of a value whose type implements `Drop`: `drop` needs all of it. The
    /// value can be the scrutinee or a part of it.
    fn taken_apart(&mut self, scrut: ExprId, p: PatId, is_let: bool) {
        let Some((guard, binding)) = self.guarded_binding(p) else {
            return;
        };
        let (guard_ty, moved) = (self.cx.t.pat_ty(guard), self.cx.t.pat_ty(binding));
        let (of, ty) = (self.cx.ty_name(guard_ty), self.cx.ty_name(moved));
        let span = self.cx.m.pat(binding).span;
        let hint = if is_let {
            "borrow the part where you need it, or swap it out with `std.mem.replace`".to_string()
        } else if self.rooted_in_variable(scrut) {
            let text = self.cx.place_text(scrut);
            format!("match on `&{text}` to bind references instead")
        } else {
            "match on a reference to the value to bind references instead".to_string()
        };
        let msg = format!("cannot move a part out of a `{of}`, because it implements `Drop`");
        self.cx.err(
            Diagnostic::error("E0312", msg)
                .primary(span, format!("moves a `{ty}` out of it"))
                .note("`drop` runs when the value goes away, and it may use every part")
                .hint(hint),
        );
    }

    /// The first binding in `p` that moves a part out of a value whose type
    /// implements `Drop`, and the pattern that matches the whole value.
    fn guarded_binding(&self, p: PatId) -> Option<(PatId, PatId)> {
        let t = &self.cx.t;
        let subs: Vec<PatId> = match &self.cx.m.pat(p).kind {
            // It takes the value whole, or is a variant without fields.
            PatKind::Binding(..) => return None,
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => return None,
            PatKind::Or(alts) => return alts.iter().find_map(|&a| self.guarded_binding(a)),
            PatKind::Tuple(subs) => subs.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
        };
        if t.tcx.has_drop_impl(t.pat_ty(p)) {
            return t.moving_binding(self.cx.m, p).map(|b| (p, b));
        }
        subs.iter().find_map(|&s| self.guarded_binding(s))
    }

    /// Checks the parts of `e`.
    fn visit(&mut self, e: ExprId) {
        if self.cx.type_exprs.contains(&e) || self.cx.t.fn_values.contains_key(&e) {
            return;
        }
        match &self.cx.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::Error => {}
            ExprKind::Closure(c) => self.closure(e, c.body),
            // The goroutine takes the function it calls, like an argument.
            ExprKind::Go(inner) => match &self.cx.m.expr(*inner).kind {
                ExprKind::Call(callee, args) => {
                    let res = self.cx.t.call_res(self.cx.m, *inner, *callee);
                    self.args(args, res.args());
                    // One that borrows or isn't a function is E0601 or
                    // E0602.
                    let tcx = &self.cx.t.tcx;
                    match res.operand() {
                        Some(f) if tcx.fn_ty(self.cx.t.ty(f)).is_some_and(|f| !f.borrowed) => {
                            self.consumed(f)
                        }
                        Some(f) => self.visit(f),
                        None => {}
                    }
                }
                _ => self.visit(*inner),
            },
            ExprKind::Ref(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _) => self.visit(*a),
            ExprKind::Index(a, index) => {
                self.visit(*a);
                self.consumed(*index);
            }
            // `?` takes its operand apart, like a moving `match`.
            ExprKind::Unary(_, a) | ExprKind::Try(a) => self.consumed(*a),
            ExprKind::Binary(_, a, b) => {
                self.operand(*a);
                self.operand(*b);
            }
            ExprKind::Assign(op, lhs, rhs) => {
                self.visit(*lhs);
                if op.is_some() {
                    self.operand(*rhs);
                } else {
                    self.consumed(*rhs);
                }
            }
            ExprKind::Call(callee, args) => {
                let res = self.cx.t.call_res(self.cx.m, e, *callee);
                self.args(args, res.args());
                if let Some(callee) = res.operand() {
                    self.visit(callee);
                }
            }
            ExprKind::MethodCall(recv, name, args) => {
                let res = self.cx.t.method.get(&e);
                match res.and_then(|res| res.receiver(&self.cx.t)) {
                    Some(ReceiverKind::Value) => self.by_value_receiver(e, *recv, *name),
                    // Borrowed, not a value (`E` in `E.V(x)`), or of a
                    // call that didn't resolve.
                    Some(ReceiverKind::Ref | ReceiverKind::RefMut) | None => self.visit(*recv),
                }
                self.args(args, self.cx.method_args(e));
            }
            ExprKind::Tuple(elems) | ExprKind::VecLit(elems) => {
                for &el in elems {
                    self.consumed(el);
                }
            }
            ExprKind::StructLit(_, fields) => {
                for f in fields {
                    self.consumed(f.value);
                }
            }
            ExprKind::If(cond, then, els) => {
                self.consumed(*cond);
                self.block(then);
                if let Some(els) = els {
                    self.consumed(*els);
                }
            }
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.scrutinee(*scrut, &[*pat], false);
                self.block(then);
                if let Some(els) = els {
                    self.consumed(*els);
                }
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                self.scrutinee(*scrut, &[*pat], false);
                self.block(body);
            }
            ExprKind::For(_, target, body) => {
                match target {
                    ForTarget::Range(lo, hi, _) => {
                        self.consumed(*lo);
                        self.consumed(*hi);
                    }
                    // A vector or a receiver by value is moved into the
                    // loop. Through a reference, it is borrowed: a
                    // vector's elements are bound as references.
                    ForTarget::Expr(t)
                        if self.cx.t.for_targets.get(t).is_some_and(|k| k.consumes()) =>
                    {
                        self.consumed(*t)
                    }
                    ForTarget::Expr(t) => self.visit(*t),
                }
                self.block(body);
            }
            ExprKind::Match(scrut, arms) => {
                let pats: Vec<PatId> = arms.iter().map(|a| a.pat).collect();
                self.scrutinee(*scrut, &pats, false);
                for arm in arms {
                    if let Some(g) = arm.guard {
                        let outer = self.guard.len();
                        self.pat_bindings(arm.pat);
                        self.consumed(g);
                        self.guard.truncate(outer);
                    }
                    self.consumed(arm.body);
                }
            }
            ExprKind::Select(arms) => {
                for head in arms.iter().filter_map(|a| a.kind.head()) {
                    self.consumed(head);
                }
                for arm in arms {
                    self.consumed(arm.body);
                }
            }
            ExprKind::While(cond, body) => {
                self.consumed(*cond);
                self.block(body);
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.consumed(*v);
                }
            }
        }
    }

    /// Whether a move of the variable `l` is one out of a closure that can
    /// run more than once: one that the variable is captured by.
    fn leaves_closure(&self, l: LocalId) -> bool {
        let depth = self.cx.t.local(l).depth as usize;
        self.closures[depth..].iter().any(|mode| match mode {
            ClosureMode::Borrow | ClosureMode::Own => true,
            ClosureMode::Once | ClosureMode::Go => false,
        })
    }

    /// The closure `e` with the body `body`. If it owns its captures, it
    /// takes them where it is written, so those are moves too.
    fn closure(&mut self, e: ExprId, body: ExprId) {
        let Some(info) = self.cx.t.closures.get(&e) else {
            return;
        };
        let mode = info.mode;
        let mut reported = false;
        for c in info.captures.clone() {
            match (mode, c.by) {
                (ClosureMode::Own | ClosureMode::Go, CaptureBy::Move) => reported |= self.taken(c),
                (
                    ClosureMode::Own | ClosureMode::Borrow | ClosureMode::Once | ClosureMode::Go,
                    _,
                ) => {}
            }
        }
        // What the body does with the variable is about the same mistake.
        if reported {
            return;
        }
        self.closures.push(mode);
        self.consumed(body);
        self.closures.pop();
    }

    /// The capture `c` is moved into a new closure: E0311 out of a closure
    /// around it that can run again, and E0307 in a guard. Returns true if
    /// it reported an error.
    fn taken(&mut self, c: Capture) -> bool {
        let local = self.cx.t.local(c.local);
        let name = self.cx.name(local.name).to_string();
        let ty = local.ty;
        let copy = self.cx.t.tcx.is_copy(ty);
        let d = if self.leaves_closure(c.local) {
            let label = if copy {
                format!("the inner closure changes `{name}`, so it takes it")
            } else {
                format!("the inner closure takes `{name}`")
            };
            let hint = match copy {
                true => {
                    format!("give the inner closure a variable of its own: `var {name} = {name}`")
                }
                false => format!(
                    "give the inner closure a copy, made before it: `let {name} = {name}.clone()`"
                ),
            };
            let d = moved_from_closure(&name).primary(c.span, label);
            let d = if self.cx.t.tcx.never_cloned(ty).is_some() {
                d
            } else {
                d.hint(hint)
            };
            self.cx.with_clone_help(d, ty)
        } else if self.guard.contains(&c.local) {
            Diagnostic::error("E0307", format!("cannot move `{name}` in a match guard"))
                .primary(c.span, format!("the closure takes `{name}`"))
                .note("if the guard fails, the value is still needed by the arms after it")
        } else {
            return false;
        };
        self.cx.err(d);
        true
    }

    /// The arguments of a call that takes them as `how` says.
    fn args(&mut self, args: &[ExprId], how: ArgUse) {
        for &a in args {
            match how {
                ArgUse::Borrowed => self.visit(a),
                ArgUse::None | ArgUse::Owned | ArgUse::Params => self.consumed(a),
            }
        }
    }

    /// `e` is an operand of a binary operator, or the right side of a
    /// compound assignment. Those that aren't Copy (strings, and values of
    /// a type parameter) are only read.
    fn operand(&mut self, e: ExprId) {
        if self.cx.t.tcx.is_copy(self.cx.t.ty(e)) {
            self.consumed(e);
        } else {
            self.visit(e);
        }
    }

    /// The receiver of a method that takes `self` by value is moved. A
    /// receiver that is a reference or an `Rc` would be moved out of
    /// (E0305), and one that is a box would have its contents moved out
    /// (E0306). A method of a trait can also take the box or the `Rc`
    /// itself, or a copy.
    fn by_value_receiver(&mut self, call: ExprId, recv: ExprId, method: Ident) {
        let tcx = &self.cx.t.tcx;
        let recv_ty = self.cx.t.ty(recv);
        let trait_self = self.cx.t.trait_self_ty(call);
        let self_ty = trait_self.unwrap_or_else(|| tcx.auto_deref(recv_ty));
        if self_ty == recv_ty {
            self.consumed(recv);
            return;
        }
        if trait_self.is_some_and(|ty| tcx.is_copy(ty)) {
            self.visit(recv);
            return;
        }
        let behind_ref = tcx.mutability_down_to(recv_ty, self_ty).is_some();
        let recv_text = self.cx.place_text(recv);
        let method = self.cx.name(method.sym).to_string();
        let label = format!("`{method}` takes `self` by value");
        let span = self.cx.span(recv);
        let temporary = !self.rooted_in_variable(recv);
        let d = if self.cx.around_rc_down_to(recv, self_ty).is_some() {
            self.cx.by_value_in_rc(recv, self_ty, &method)
        } else if temporary && behind_ref {
            Diagnostic::error(
                "E0305",
                "cannot move a value out from behind a temporary reference",
            )
            .hint(format!("call it on a copy: `(...).clone().{method}(...)`"))
        } else if temporary {
            Diagnostic::error("E0306", "cannot move a value out of a temporary box").hint(format!(
                "take the value out first: `Box.into_inner(...).{method}(...)`"
            ))
        } else if behind_ref {
            let msg = format!("cannot move out of `*{recv_text}`, which is behind a reference");
            Diagnostic::error("E0305", msg).hint(format!(
                "call it on a copy: `{recv_text}.clone().{method}(...)`"
            ))
        } else {
            let msg = format!("cannot move `*{recv_text}` out of the box `{recv_text}`");
            Diagnostic::error("E0306", msg).hint(format!(
                "take the value out first: `Box.into_inner({recv_text}).{method}(...)`"
            ))
        };
        self.cx.err(d.primary(span, label));
        self.visit(recv);
    }

    /// Adds the variables bound by `p` to the guard set.
    fn pat_bindings(&mut self, p: PatId) {
        if let Some(&l) = self.cx.t.pat_local.get(&p) {
            self.guard.push(l);
        }
        let subs: Vec<PatId> = match &self.cx.m.pat(p).kind {
            PatKind::Tuple(subs) | PatKind::Or(subs) => subs.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
            PatKind::Binding(..) | PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
        };
        for s in subs {
            self.pat_bindings(s);
        }
    }
}

/// E0311 for a move of the variable `name` out of a closure that captured
/// it. The next run would find it gone.
fn moved_from_closure(name: &str) -> Diagnostic {
    let msg = format!("cannot move `{name}` out of a closure that can run more than once");
    Diagnostic::error("E0311", msg)
        .note("the closure keeps what it captures, and needs it when it runs again")
}

/// The hint for a move out of `text`, which is behind a `&mut`
/// reference: swap a new value in with `std.mem.replace` (or take it with
/// `std.mem.take`, if its type `takes` an empty value), or copy it. For
/// `*r` with `r` a variable, the reference `r` itself is passed.
fn replace_hint(text: &str, takes: bool) -> String {
    let is_name = |r: &&str| r.chars().all(|c| c.is_alphanumeric() || c == '_');
    match text.strip_prefix('*').filter(is_name) {
        Some(r) => format!("{}, or copy it with `{r}.clone()`", swap_out(r, takes)),
        None => format!(
            "{}, or copy it with `{text}.clone()`",
            swap_out(&format!("&mut {text}"), takes)
        ),
    }
}

/// How to get a value out from behind the `&mut` reference `r`: take it
/// with `std.mem.take` if its type `takes` an empty value, otherwise swap
/// another value in with `std.mem.replace`.
fn swap_out(r: &str, takes: bool) -> String {
    if takes {
        format!("take it out with `std.mem.take({r})`")
    } else {
        format!("swap it out with `std.mem.replace({r}, new_value)`")
    }
}

/// The hint for a move out of `text` that should borrow instead. For a
/// scrutinee, matching on a reference makes the bindings references. A
/// dereference `*r` is suggested as `r` itself, since `.clone()` and
/// matching see through references.
fn borrow_hint(text: &str, scrutinee: bool) -> String {
    match (text.strip_prefix('*'), scrutinee) {
        (Some(r), true) => {
            format!("match on `{r}` itself to bind references instead, or on `{r}.clone()`")
        }
        (None, true) => {
            format!("match on `&{text}` to bind references instead, or on `{text}.clone()`")
        }
        (Some(r), false) => {
            format!("use the reference `{r}` itself, or copy the value with `{r}.clone()`")
        }
        (None, false) => format!("borrow it with `&{text}`, or copy it with `{text}.clone()`"),
    }
}
