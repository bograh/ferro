//! `Rc[T]`: the functions `Rc.new`, `Rc.try_unwrap`, `Rc.ptr_eq` and
//! `Rc.count`, and what the checker says about places inside an `Rc`.
//!
//! An `Rc` is a handle to a value that other handles may share, so the
//! value never changes: everything reached through an `Rc` counts as
//! behind a `&`. `TyCtx::deref_mutability` and `place_mutability` say so,
//! and the checks follow from that; this file words the errors.
//!
//! Unlike the older built-in names, `Rc` isn't reserved: a type or a
//! variable of the program that is called `Rc` wins.

use ferro_diag::Diagnostic;
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, Generic};
use crate::{BuiltinEnum, Coercion, MethodRes, RcFn, Ty, TyKind};

/// The functions of `Rc`, for hints.
const RC_FNS: &str = "`Rc` has `Rc.new(value)`, `Rc.try_unwrap(r)`, `Rc.ptr_eq(&a, &b)` and `Rc.count(&r)`; `r.clone()` makes another handle";

/// The `Rc` that a place is inside of: `derefs` dereferences of `handle`
/// give its contents.
#[derive(Clone, Copy)]
pub(crate) struct AroundRc {
    handle: ExprId,
    derefs: usize,
}

/// Why a place can only be read, for messages.
pub(crate) struct ReadOnly {
    /// Where the place is: "behind a `&` reference" or "inside an `Rc`".
    pub(crate) place: &'static str,
    pub(crate) in_rc: bool,
    pub(crate) hint: String,
}

impl Checker<'_> {
    /// The built-in generic type called `sym`, unless the program has a
    /// type of its own, or a type parameter in scope, with that name.
    pub(crate) fn generic_named(&self, sym: Symbol) -> Option<Generic> {
        Generic::named(self.name(sym)).filter(|g| g.is_reserved() || !self.is_own_type_name(sym))
    }

    /// Whether the program declares a type or, for the code that is being
    /// checked, a type parameter called `sym`.
    fn is_own_type_name(&self, sym: Symbol) -> bool {
        self.names().types.contains_key(&sym) || self.type_param(sym).is_some()
    }

    /// True if `e` is the name of the built-in `Rc`, and not a variable, a
    /// type or a type parameter of the program.
    pub(crate) fn is_rc_name(&self, e: ExprId) -> bool {
        self.is_builtin_name(e, "Rc") && self.named_type(e).is_none()
    }

    /// `Rc.name(args)`, or `Rc[T].name(args)` with `written` the type
    /// `Rc[T]`, which the arguments must fit. Otherwise the expected type
    /// flows into the argument: `let r: Rc[u8] = Rc.new(1)` holds a `u8`.
    pub(crate) fn rc_call(
        &mut self,
        e: ExprId,
        name: Ident,
        args: &[ExprId],
        written: Option<Ty>,
        expected: Option<Ty>,
    ) -> Ty {
        let method = self.name(name.sym).to_string();
        let Some(f) = RcFn::named(&method) else {
            self.check_args_only(args);
            let msg = format!("no associated function named `{method}` found for type `Rc`");
            self.err(
                Diagnostic::error("E0225", msg)
                    .primary(name.span, "not found")
                    .hint(RC_FNS),
            );
            return Ty::ERROR;
        };
        // Recorded even if the arguments are wrong, so that `&` in them
        // counts as a call argument (E0310).
        self.t.method.insert(e, MethodRes::Rc(f));
        if args.len() != f.arity() {
            self.check_args_only(args);
            let msg = format!(
                "function `Rc.{method}` takes {} argument(s) but {} were supplied",
                f.arity(),
                args.len()
            );
            let span = self.span(e);
            self.err(Diagnostic::error("E0203", msg).primary(span, ""));
            return match f {
                RcFn::New | RcFn::TryUnwrap => Ty::ERROR,
                RcFn::PtrEq => Ty::BOOL,
                RcFn::Count => Ty::I64,
            };
        }
        if let Some(rc) = written {
            return self.rc_type_call(f, rc, args);
        }
        match f {
            RcFn::New => {
                let hint = expected.and_then(|t| self.t.tcx.rc_inner(t));
                match self.expr_with(args[0], hint) {
                    // No `Rc` is made.
                    ty @ (Ty::ERROR | Ty::NEVER) => ty,
                    ty => self.t.tcx.intern(TyKind::Rc(ty)),
                }
            }
            RcFn::TryUnwrap => {
                let hint = expected.and_then(|t| self.t.tcx.builtin_payload(t, BuiltinEnum::ERR));
                let ty = self.expr_with(args[0], hint);
                match self.t.tcx.rc_inner(ty) {
                    Some(inner)
                        if self.needs_size(inner, self.span(args[0]), "`Rc.try_unwrap`") =>
                    {
                        Ty::ERROR
                    }
                    Some(inner) => self.t.tcx.result(inner, ty),
                    None => self.not_an_rc(args[0], ty, false),
                }
            }
            RcFn::PtrEq => match self.rc_ref_arg(args[0]) {
                Ok(param) => {
                    let never = self.expect_arg(args[1], param) == Ty::NEVER;
                    if never { Ty::NEVER } else { Ty::BOOL }
                }
                Err(ty) => {
                    self.expr(args[1]);
                    if ty == Ty::NEVER { ty } else { Ty::BOOL }
                }
            },
            RcFn::Count => match self.rc_ref_arg(args[0]) {
                Err(Ty::NEVER) => Ty::NEVER,
                Ok(_) | Err(_) => Ty::I64,
            },
        }
    }

    /// `f` with the type `rc` written before it, and the right number of
    /// arguments.
    fn rc_type_call(&mut self, f: RcFn, rc: Ty, args: &[ExprId]) -> Ty {
        let inner = self.t.tcx.rc_inner(rc).expect("an `Rc`");
        let what = format!("`Rc.{}`", f.name());
        if matches!(f, RcFn::New | RcFn::TryUnwrap)
            && self.needs_size(inner, self.span(args[0]), &what)
        {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        let (param, ret) = match f {
            RcFn::New => (inner, rc),
            RcFn::TryUnwrap => (rc, self.t.tcx.result(inner, rc)),
            RcFn::PtrEq => (self.t.tcx.intern(TyKind::Ref(false, rc)), Ty::BOOL),
            RcFn::Count => (self.t.tcx.intern(TyKind::Ref(false, rc)), Ty::I64),
        };
        let mut never = false;
        for &a in args {
            never |= self.expect_arg(a, param) == Ty::NEVER;
        }
        if never { Ty::NEVER } else { ret }
    }

    /// Checks the argument `a`, a reference to an `Rc` (through any boxes,
    /// as for a parameter of type `&Rc[T]`). Gives the parameter type, or
    /// the type of `a` if it is something else.
    fn rc_ref_arg(&mut self, a: ExprId) -> Result<Ty, Ty> {
        let ty = self.expr(a);
        let mut inner = self.t.tcx.pointee(ty).map(|(t, _)| t);
        while let Some(boxed) = inner.and_then(|t| self.t.tcx.box_inner(t)) {
            inner = Some(boxed);
        }
        let Some(rc) = inner.filter(|&t| self.t.tcx.rc_inner(t).is_some()) else {
            return Err(self.not_an_rc(a, ty, true));
        };
        let param = self.t.tcx.intern(TyKind::Ref(false, rc));
        if let Some(boxes) = self.ref_coercion(ty, param, false) {
            self.t.coercions.insert(a, Coercion { boxes, to: param });
        }
        Ok(param)
    }

    /// E0202 for the argument `a`, of type `ty`, where an `Rc` (or, with
    /// `by_ref`, a reference to one) is wanted.
    fn not_an_rc(&mut self, a: ExprId, ty: Ty, by_ref: bool) -> Ty {
        if matches!(ty, Ty::ERROR | Ty::NEVER) {
            return ty;
        }
        let amp = if by_ref { "&" } else { "" };
        let msg = format!("expected `{amp}Rc[_]`, found `{}`", self.ty_name(ty));
        let d = Diagnostic::error("E0202", "mismatched types").primary(self.span(a), msg);
        let d = match self.expr_text(a) {
            Some(text) if by_ref && self.t.tcx.rc_inner(ty).is_some() => {
                d.hint(format!("borrow it: `&{text}`"))
            }
            _ => d,
        };
        self.err(d);
        Ty::ERROR
    }

    /// `r.count(&s)` and the like: the functions of `Rc` aren't methods.
    /// Returns true if it reported that.
    pub(crate) fn rc_fn_as_method(&mut self, recv: ExprId, name: Ident, args: &[ExprId]) -> bool {
        let recv_ty = self.t.ty(recv);
        let method = self.name(name.sym).to_string();
        let Some(f) = RcFn::named(&method).filter(|_| self.rc_level(recv_ty).is_some()) else {
            return false;
        };
        self.check_args_only(args);
        let r = self.expr_text(recv).unwrap_or_else(|| "r".to_string());
        let call = match f {
            RcFn::New => "Rc.new(value)".to_string(),
            RcFn::TryUnwrap => format!("Rc.try_unwrap({r})"),
            RcFn::PtrEq => format!("Rc.ptr_eq(&{r}, &other)"),
            RcFn::Count => format!("Rc.count(&{r})"),
        };
        let msg = format!(
            "no method named `{method}` found for type `{}`",
            self.ty_name(recv_ty)
        );
        self.err(
            Diagnostic::error("E0225", msg)
                .primary(name.span, "method not found")
                .hint(format!("`{method}` is a function of `Rc`: `{call}`")),
        );
        true
    }

    // ----- places inside an `Rc` -----------------------------------------

    /// How many dereferences of a value of type `ty` give the contents of
    /// the innermost `Rc` that they go through, if there is one.
    fn rc_level(&self, ty: Ty) -> Option<usize> {
        self.rc_level_down_to(ty, self.t.tcx.auto_deref(ty))
    }

    /// `rc_level` for an auto-deref that stops at the type `last`.
    fn rc_level_down_to(&self, mut ty: Ty, last: Ty) -> Option<usize> {
        let mut found = None;
        let mut n = 0;
        while ty != last
            && let Some(inner) = self.t.tcx.deref_target(ty)
        {
            n += 1;
            if self.t.tcx.rc_inner(ty).is_some() {
                found = Some(n);
            }
            ty = inner;
        }
        found
    }

    /// The innermost `Rc` that the place `e` is inside of, if any.
    pub(crate) fn around_rc(&self, e: ExprId) -> Option<AroundRc> {
        match self.m.expr(e).kind {
            ExprKind::Field(base, _)
            | ExprKind::TupleField(base, _, _)
            | ExprKind::Index(base, _) => self.around_rc_deref(base),
            ExprKind::Deref(base) if self.t.tcx.rc_inner(self.t.ty(base)).is_some() => {
                Some(AroundRc {
                    handle: base,
                    derefs: 1,
                })
            }
            ExprKind::Deref(base) => self.around_rc(base),
            _ => None,
        }
    }

    /// `around_rc` for what auto-deref of `e` gives.
    pub(crate) fn around_rc_deref(&self, e: ExprId) -> Option<AroundRc> {
        self.around_rc_down_to(e, self.t.tcx.auto_deref(self.t.ty(e)))
    }

    /// `around_rc_deref` for an auto-deref that stops at the type `last`.
    pub(crate) fn around_rc_down_to(&self, e: ExprId, last: Ty) -> Option<AroundRc> {
        match self.rc_level_down_to(self.t.ty(e), last) {
            Some(derefs) => Some(AroundRc { handle: e, derefs }),
            None => self.around_rc(e),
        }
    }

    /// The type of the contents of `rc`.
    fn contents_ty(&self, rc: AroundRc) -> Ty {
        let mut ty = self.t.ty(rc.handle);
        for _ in 0..rc.derefs {
            ty = self.t.tcx.deref_target(ty).unwrap_or(ty);
        }
        ty
    }

    /// `(*r).clone()`: a copy of the contents of `rc`, if its handle can be
    /// written in a hint.
    fn copy_of_contents(&self, rc: AroundRc) -> Option<String> {
        let text = self.place_text(rc.handle);
        let is_place = self.is_place_form(rc.handle) && !text.contains("this value");
        is_place.then(|| format!("({}{text}).clone()", "*".repeat(rc.derefs)))
    }

    /// Why the place `e`, or what auto-deref of it down to the type
    /// `last` gives, can only be read.
    pub(crate) fn read_only(&self, e: ExprId, last: Option<Ty>) -> ReadOnly {
        let rc = match last {
            Some(last) => self.around_rc_down_to(e, last),
            None => self.around_rc(e),
        };
        match rc {
            Some(rc) => {
                let mut hint = "the value in an `Rc` may have other owners, so it can't be changed"
                    .to_string();
                if self.t.tcx.never_cloned(self.contents_ty(rc)).is_none() {
                    let copy = match self.copy_of_contents(rc) {
                        Some(copy) => format!("change a copy of it, `{copy}`,"),
                        None => "change a copy of it".to_string(),
                    };
                    hint += &format!("; {copy} and put that in a new `Rc`");
                }
                ReadOnly {
                    place: "inside an `Rc`",
                    in_rc: true,
                    hint,
                }
            }
            None => ReadOnly {
                place: "behind a `&` reference",
                in_rc: false,
                hint: self.behind_ref_hint(e),
            },
        }
    }

    /// The hint for passing a reference of type `found` as a `&mut`, if
    /// that would go through an `Rc`.
    pub(crate) fn rc_as_mut_hint(&self, found: Ty) -> Option<&'static str> {
        self.rc_level(found)
            .map(|_| "the value in an `Rc` may have other owners, so it can't be passed as `&mut`")
    }

    /// E0305 for a move of the place `e`, which is inside `rc`. The value
    /// is matched on if `scrutinee` is set.
    pub(crate) fn move_out_of_rc(&self, e: ExprId, rc: AroundRc, scrutinee: bool) -> Diagnostic {
        let text = self.place_text(e);
        let label = format!("moves a `{}` out of an `Rc`", self.ty_name(self.t.ty(e)));
        if self.copy_of_contents(rc).is_none() {
            return Diagnostic::error("E0305", "cannot move a value out of an `Rc`")
                .primary(self.span(e), label)
                .hint("store the `Rc` in a variable first, then borrow what it holds or copy it with `.clone()`");
        }
        let copy = match self.m.expr(e).kind {
            ExprKind::Deref(_) => format!("({text}).clone()"),
            _ => format!("{text}.clone()"),
        };
        let mut hint = if scrutinee {
            format!("match on `&{text}` to bind references instead, or on `{copy}`")
        } else {
            format!("borrow it with `&{text}`, or copy it with `{copy}`")
        };
        // The whole contents can be taken out through the last handle.
        if matches!(self.m.expr(e).kind, ExprKind::Deref(base) if base == rc.handle)
            && matches!(self.m.expr(rc.handle).kind, ExprKind::Name(_))
        {
            let r = self.place_text(rc.handle);
            hint += &format!("; `Rc.try_unwrap({r})` takes it out if there is no other handle");
        }
        let msg = format!("cannot move out of `{text}`, which is inside an `Rc`");
        Diagnostic::error("E0305", msg)
            .primary(self.span(e), label)
            .hint(hint)
    }

    /// E0305 for calling `method`, which takes `self` by value, on what
    /// auto-deref of `recv` down to the type `last` gives, which is inside
    /// an `Rc`.
    pub(crate) fn by_value_in_rc(&self, recv: ExprId, last: Ty, method: &str) -> Diagnostic {
        let mut derefs = 0;
        let mut ty = self.t.ty(recv);
        while ty != last
            && let Some(inner) = self.t.tcx.deref_target(ty)
        {
            ty = inner;
            derefs += 1;
        }
        let copy = self.copy_of_contents(AroundRc {
            handle: recv,
            derefs,
        });
        let msg = match &copy {
            Some(_) => format!(
                "cannot move out of `{}{}`, which is inside an `Rc`",
                "*".repeat(derefs),
                self.place_text(recv)
            ),
            None => "cannot move a value out of an `Rc`".to_string(),
        };
        let copy = copy.unwrap_or_else(|| "(*r).clone()".to_string());
        Diagnostic::error("E0305", msg).hint(format!("call it on a copy: `{copy}.{method}(...)`"))
    }

    /// `for x in &mut v` where `v` is reached through an `Rc`: the borrow
    /// is of the handle, but the loop would change what it holds. Reports
    /// E0302 and returns true.
    pub(crate) fn mut_loop_over_rc(&mut self, target: ExprId) -> bool {
        let ExprKind::Ref(true, a) = self.m.expr(target).kind else {
            return false;
        };
        if self.rc_level(self.t.ty(a)).is_none() {
            return false;
        }
        let why = self.read_only(a, Some(self.t.tcx.auto_deref(self.t.ty(a))));
        let what = match self.expr_text(a) {
            Some(text) => format!("the elements of `{text}`"),
            None => "these elements".to_string(),
        };
        let msg = format!("cannot borrow {what} as mutable, as they are inside an `Rc`");
        self.err(
            Diagnostic::error("E0302", msg)
                .primary(self.span(target), why.place)
                .hint(why.hint),
        );
        true
    }

    /// True if `ty`, without its references, is a box or an `Rc`, which
    /// patterns don't look into.
    pub(crate) fn is_opaque_owner(&self, ty: Ty) -> bool {
        let ty = self.t.tcx.strip_refs(ty);
        self.t.tcx.box_inner(ty).is_some() || self.t.tcx.rc_inner(ty).is_some()
    }
}
