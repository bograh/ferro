//! `Mutex[T]`: `Mutex.new(v)`, `Mutex.into_inner(m)` and `m.lock(f)`.
//!
//! `Mutex` is a built-in type like `Rc`: a type or a variable of the
//! program with that name wins. `lock` borrows the mutex, through any
//! references, boxes and `Rc`s, like a method with `&self`. Its function
//! is a borrowing closure that gets a `&mut T`, so nothing it is given can
//! leave it: it can't return or store a reference (E0310). It runs
//! exactly once, so a closure written there may move what it captured, as
//! the closures of `Option.map` may.

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{MethodRes, MutexFn, Ty, TyKind};

/// The functions of `Mutex`, for hints.
const MUTEX_FNS: &str = "`Mutex` has `Mutex.new(value)`, `Mutex.into_inner(m)` and `m.lock(f)`";

impl Checker<'_> {
    /// True if `e` is the name of the built-in `Mutex`, and not a
    /// variable, a type or a type parameter of the program.
    pub(crate) fn is_mutex_name(&self, e: ExprId) -> bool {
        self.is_builtin_name(e, "Mutex") && self.named_type(e).is_none()
    }

    /// `Mutex.name(args)`, or `Mutex[T].name(args)` with `written` the
    /// type `Mutex[T]`. Otherwise the expected type flows into the
    /// argument: `let m: Mutex[u8] = Mutex.new(1)` holds a `u8`.
    pub(crate) fn mutex_call(
        &mut self,
        e: ExprId,
        name: Ident,
        args: &[ExprId],
        written: Option<Ty>,
        expected: Option<Ty>,
    ) -> Ty {
        let method = self.name(name.sym).to_string();
        let f = match method.as_str() {
            "new" => MutexFn::New,
            "into_inner" => MutexFn::IntoInner,
            _ => {
                self.check_args_only(args);
                let msg = format!("no associated function named `{method}` found for type `Mutex`");
                self.err(
                    Diagnostic::error("E0225", msg)
                        .primary(name.span, "not found")
                        .hint(MUTEX_FNS),
                );
                return Ty::ERROR;
            }
        };
        // Recorded even if the arguments are wrong, so that `&` in them
        // counts as a call argument (E0310).
        self.t.method.insert(e, MethodRes::Mutex(f));
        if args.len() != 1 {
            self.check_args_only(args);
            let msg = format!(
                "function `Mutex.{method}` takes 1 argument(s) but {} were supplied",
                args.len()
            );
            let span = self.span(e);
            self.err(Diagnostic::error("E0203", msg).primary(span, ""));
            return Ty::ERROR;
        }
        let known = |t: Option<Ty>| t.filter(|t| !matches!(*t, Ty::ERROR | Ty::NEVER));
        match f {
            MutexFn::New => {
                let hint = known(written.or(expected)).and_then(|t| self.t.tcx.mutex_inner(t));
                let ty = match (written, hint) {
                    (Some(_), Some(inner)) => {
                        self.check_call_args(e, "function `Mutex.new`", &[inner], args);
                        inner
                    }
                    _ => self.expr_with(args[0], hint),
                };
                match ty {
                    // No mutex is made.
                    Ty::ERROR | Ty::NEVER => ty,
                    ty => {
                        if self.needs_size(ty, self.span(args[0]), "`Mutex.new`") {
                            return Ty::ERROR;
                        }
                        self.t.tcx.intern(TyKind::Mutex(ty))
                    }
                }
            }
            MutexFn::IntoInner => {
                let hint = match written {
                    Some(m) => Some(m),
                    None => known(expected).map(|t| self.t.tcx.intern(TyKind::Mutex(t))),
                };
                let ty = match written {
                    Some(m) => {
                        self.check_call_args(e, "function `Mutex.into_inner`", &[m], args);
                        m
                    }
                    None => self.expr_with(args[0], hint),
                };
                match self.t.tcx.mutex_inner(ty) {
                    Some(inner) => inner,
                    None if matches!(ty, Ty::ERROR | Ty::NEVER) => ty,
                    None => {
                        self.t.method.remove(&e);
                        let span = self.span(args[0]);
                        let msg = format!("expected `Mutex[_]`, found `{}`", self.ty_name(ty));
                        self.err(Diagnostic::error("E0202", msg).primary(span, ""));
                        Ty::ERROR
                    }
                }
            }
            MutexFn::Lock => unreachable!("a method"),
        }
    }

    /// `recv.name(args)` where the receiver, through any references, boxes
    /// and `Rc`s, is the mutex `self_ty`.
    pub(crate) fn mutex_method(
        &mut self,
        e: ExprId,
        self_ty: Ty,
        name: Ident,
        args: &[ExprId],
    ) -> Ty {
        let inner = self.t.tcx.mutex_inner(self_ty).expect("a mutex");
        let method = self.name(name.sym).to_string();
        if method != "lock" {
            self.check_args_only(args);
            let msg = format!(
                "no method named `{method}` found for type `{}`",
                self.ty_name(self_ty)
            );
            let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
            self.err(d.hint(MUTEX_FNS));
            return Ty::ERROR;
        }
        // Recorded first, so that `&` in the arguments counts as a call
        // argument (E0310).
        self.t.method.insert(e, MethodRes::Mutex(MutexFn::Lock));
        let what = "method `lock`";
        let mutex_ref = self.t.tcx.intern(TyKind::Ref(false, self_ty));
        if !self.check_arg_count(e, what, &[mutex_ref], args) {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        let param = self.t.tcx.intern(TyKind::Ref(true, inner));
        let Some(f) = self.callback(args[0], vec![param], Ty::ERROR, true) else {
            return Ty::ERROR;
        };
        if self.t.ty(args[0]) == Ty::NEVER {
            return Ty::NEVER;
        }
        f.ret
    }
}
