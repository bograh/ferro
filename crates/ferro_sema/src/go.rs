//! `go f(x)` and `go fn() { ... }`: starting a goroutine, which gives a
//! `Task[T]`, and `t.join()`.
//!
//! A goroutine owns everything it is given, so that it never holds a
//! reference to a value that the goroutine that started it drops. The call
//! after `go` is checked as any call is, and then:
//!
//! - an argument that borrows, a borrowed function, or a method that
//!   borrows its receiver is E0601;
//! - a function value is moved in, like an argument (see `MoveCheck`);
//! - a closure owns its captures (`ClosureMode::Go`), and E0601 is reported
//!   for one that would capture a reference.
//!
//! Anything that isn't a call of a function of the program, a method or a
//! function value, or a closure without parameters, is E0602.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{CallRes, Capture, ClosureMode, FnTy, MethodRes, Ty, TyKind};

const OWN_HINT: &str =
    "move a value in, or a copy made with `.clone()`; to share one, put it in an `Rc`";

impl Checker<'_> {
    /// `go inner`, written as `e`.
    pub(crate) fn go_expr(&mut self, e: ExprId, inner: ExprId, expected: Option<Ty>) -> Ty {
        let hint = expected.and_then(|t| self.t.tcx.task_result(t));
        let ret = match &self.m.expr(inner).kind {
            ExprKind::Closure(c) if c.params.is_empty() => {
                let hint = hint.map(|ret| {
                    self.t.tcx.intern_fn(FnTy {
                        mutable: true,
                        borrowed: false,
                        params: vec![],
                        ret,
                    })
                });
                self.go_closure = Some(inner);
                let ty = self.expr_with(inner, hint);
                self.go_closure = None;
                match self.t.tcx.fn_ty(ty) {
                    Some(f) => f.ret,
                    None => Ty::ERROR,
                }
            }
            ExprKind::Closure(c) => {
                self.expr_with(inner, Some(Ty::ERROR));
                let span = c.params[0].span.to(c.params[c.params.len() - 1].span);
                self.err(
                    Diagnostic::error("E0602", "a goroutine's closure can't take parameters")
                        .primary(span, "nothing would pass these")
                        .hint("capture the values instead: `go fn() { work(x) }`"),
                );
                Ty::ERROR
            }
            ExprKind::Call(..) | ExprKind::MethodCall(..) => {
                // A `Box[dyn T]` that is expected would change the call.
                let hint = hint.filter(|&t| self.t.tcx.dyn_inside(t).is_none());
                let ty = self.expr_with(inner, hint);
                if ty != Ty::ERROR && !self.go_call(e, inner) {
                    return Ty::ERROR;
                }
                ty
            }
            _ => {
                let ty = self.expr(inner);
                if ty != Ty::ERROR {
                    self.not_a_go_call(e, inner, "this isn't a call");
                }
                return Ty::ERROR;
            }
        };
        match ret {
            Ty::ERROR => Ty::ERROR,
            // `go f(return 3)`: no goroutine starts.
            Ty::NEVER => Ty::NEVER,
            ret => self.t.tcx.intern(TyKind::Task(ret)),
        }
    }

    /// E0602 for `go inner`, written as `e`.
    fn not_a_go_call(&mut self, e: ExprId, inner: ExprId, label: &str) {
        self.err(
            Diagnostic::error("E0602", "`go` needs a call or a closure without parameters")
                .primary(self.span(inner), label)
                .hint("run it in a closure: `go fn() { ... }`"),
        );
        self.t.expr_ty[e.0 as usize] = Ty::ERROR;
    }

    /// The checks of `go` for the call `call`, which has a type. Returns
    /// false if it reported an error.
    fn go_call(&mut self, e: ExprId, call: ExprId) -> bool {
        match &self.m.expr(call).kind {
            ExprKind::Call(callee, args) => match self.t.call_res(self.m, call, *callee) {
                CallRes::Fn(id) => {
                    let params = self.t.fn_info(id).sig.params.clone();
                    self.go_args(&params, args)
                }
                CallRes::Expr(callee) => {
                    let ty = self.t.ty(callee);
                    match self.t.tcx.fn_ty(ty) {
                        Some(f) if f.borrowed => {
                            let label = match self.is_place_form(callee) {
                                true => {
                                    format!("`{}` is a borrowed function", self.place_text(callee))
                                }
                                false => "this is a borrowed function".to_string(),
                            };
                            self.borrows(self.span(callee), label);
                            false
                        }
                        Some(f) => self.go_args(&f.params, args),
                        None if self.t.tcx.pointee(ty).is_some() => {
                            let label = format!("this is a `{}`", self.ty_name(ty));
                            self.borrows(self.span(callee), label);
                            false
                        }
                        None => {
                            self.not_a_go_call(e, call, "a function inside another value");
                            false
                        }
                    }
                }
                CallRes::Builtin(_) => {
                    self.not_a_go_call(e, call, "a built-in function");
                    false
                }
                CallRes::Variant(..) => {
                    self.not_a_go_call(e, call, "this makes a value, it calls nothing");
                    false
                }
                CallRes::Unresolved => false,
            },
            ExprKind::MethodCall(recv, name, args) => {
                let Some(&res) = self.t.method.get(&call) else {
                    if self.t.variant.contains_key(&call) {
                        self.not_a_go_call(e, call, "this makes a value, it calls nothing");
                    }
                    return false;
                };
                match res {
                    MethodRes::Method(id) => {
                        let info = self.t.fn_info(id).clone();
                        let receiver = info.receiver.expect("a method");
                        if receiver != ReceiverKind::Value {
                            let what = match receiver {
                                ReceiverKind::RefMut => "&mut self",
                                _ => "&self",
                            };
                            let text = self.base_text(*recv);
                            let label = format!("`{}` takes `{what}`", self.name(name.sym));
                            let span = self.span(*recv).to(name.span);
                            self.err(
                                Diagnostic::error("E0601", "a goroutine can't borrow")
                                    .primary(span, label)
                                    .note("the goroutine may run after the value it borrows is gone")
                                    .hint(format!(
                                        "move the value into a closure: `go fn() {{ {text}.{}({}) }}`",
                                        self.name(name.sym),
                                        if args.is_empty() { "" } else { ".." }
                                    )),
                            );
                            return false;
                        }
                        self.go_args(&info.sig.params[1..], args)
                    }
                    MethodRes::Assoc(id) => {
                        let params = self.t.fn_info(id).sig.params.clone();
                        self.go_args(&params, args)
                    }
                    MethodRes::Field { .. } => {
                        let text = self.base_text(*recv);
                        let span = self.span(*recv).to(name.span);
                        self.err(
                            Diagnostic::error(
                                "E0306",
                                format!(
                                    "cannot move the function out of `{text}.{}`",
                                    self.name(name.sym)
                                ),
                            )
                            .primary(span, "the goroutine would take it out of its field")
                            .hint(format!(
                                "move all of it into a closure: `go fn() {{ {text}.{}({}) }}`",
                                self.name(name.sym),
                                if args.is_empty() { "" } else { ".." }
                            )),
                        );
                        false
                    }
                    _ => {
                        self.not_a_go_call(e, call, "a built-in function");
                        false
                    }
                }
            }
            _ => unreachable!("a call"),
        }
    }

    /// E0601 for each argument in `args` whose parameter in `params`
    /// borrows. Returns false if there was one.
    fn go_args(&mut self, params: &[Ty], args: &[ExprId]) -> bool {
        let mut ok = true;
        for (&p, &a) in params.iter().zip(args) {
            if self.t.tcx.contains_ref(p) {
                let label = format!("this is passed as a `{}`", self.ty_name(p));
                self.borrows(self.span(a), label);
                ok = false;
            }
        }
        ok
    }

    /// E0601 at `span`.
    fn borrows(&mut self, span: Span, label: String) {
        self.err(
            Diagnostic::error("E0601", "a goroutine can't borrow")
                .primary(span, label)
                .note("the goroutine may run after the value it borrows is gone")
                .hint(OWN_HINT),
        );
    }

    /// E0601 for each reference among the `captures` of a closure after
    /// `go`.
    pub(crate) fn go_captured_refs(&mut self, captures: &[Capture], depth: u32) {
        for c in captures {
            let local = self.t.local(c.local).clone();
            if !self.t.tcx.contains_ref(local.ty) {
                continue;
            }
            let reported = self.t.closures.values().any(|inner| {
                inner.depth > depth
                    && matches!(inner.mode, ClosureMode::Own | ClosureMode::Go)
                    && inner.captures.iter().any(|i| i.span == c.span)
            });
            if reported {
                continue;
            }
            let name = self.name(local.name).to_string();
            let label = format!("`{name}` is a `{}`", self.ty_name(local.ty));
            self.borrows(c.span, label);
        }
    }
}
