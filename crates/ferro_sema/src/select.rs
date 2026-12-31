//! `select`: waits on several receivers at once.
//!
//! An arm is `pattern = rx.recv() => body` or `default => body`; anything
//! else is E0603. The receivers are checked first, in order, as they are
//! worked out before `select` waits. The pattern gets the `Option[T]` that
//! `recv()` gives, so it must match every value, `None` included. Like a
//! `match`, every arm gives a value of the same type.

use std::collections::HashMap;

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{ChanMethod, MethodRes, Ty};

/// How an arm is written, for hints.
const ARM_HINT: &str = "an arm is `value = rx.recv() => ...`, or `default => ...`";

impl Checker<'_> {
    pub(crate) fn select_expr(&mut self, arms: &[SelectArm], expected: Option<Ty>) -> Ty {
        // The receivers, in order, with the type of what each gives.
        let mut received = vec![];
        let mut default: Option<ferro_diag::Span> = None;
        for arm in arms {
            match arm.kind {
                SelectArmKind::Recv(_, call) => {
                    let ty = self.expr(call);
                    let is_recv = matches!(
                        self.t.method.get(&call),
                        Some(MethodRes::Chan(ChanMethod::Recv))
                    );
                    if !is_recv && ty != Ty::ERROR {
                        self.not_a_recv(call, "this isn't a `recv()` of a `Receiver`");
                    }
                    if is_recv {
                        // For lowering, which writes the value through it.
                        self.t.tcx.intern(crate::TyKind::Ref(true, ty));
                    }
                    received.push(if is_recv { ty } else { Ty::ERROR });
                }
                SelectArmKind::Default => {
                    if let Some(first) = default {
                        let d = Diagnostic::error("E0603", "a `select` has a second `default`")
                            .primary(arm.head, "another `default`")
                            .secondary(first, "the first one is here")
                            .hint("a `select` runs at most one `default` arm");
                        self.err(d);
                    }
                    default.get_or_insert(arm.head);
                    received.push(Ty::ERROR);
                }
                SelectArmKind::Other(e) => {
                    self.expr(e);
                    let label = match self.t.method.get(&e) {
                        Some(MethodRes::Chan(ChanMethod::Send)) => {
                            "a `select` can't send yet; only receive"
                        }
                        Some(MethodRes::Chan(ChanMethod::Recv)) => {
                            "the value needs a name: `v = rx.recv()`, or `_ = rx.recv()`"
                        }
                        _ => "this isn't `pattern = rx.recv()`",
                    };
                    self.not_a_recv(e, label);
                    received.push(Ty::ERROR);
                }
            }
        }
        let mut result = Ty::NEVER;
        for (arm, &ty) in arms.iter().zip(&received) {
            self.scopes.push(HashMap::new());
            if let SelectArmKind::Recv(pat, _) = arm.kind {
                self.bind_pat(pat, ty, false);
                if ty != Ty::ERROR && !self.irrefutable(pat, ty) {
                    let span = self.m.pat(pat).span;
                    let d = Diagnostic::error("E0603", "refutable pattern in a `select` arm")
                        .primary(span, "this pattern doesn't match every value")
                        .note("`recv()` gives `None` once every sender is gone")
                        .hint("bind the value with a name, and `match` on it in the arm");
                    self.err(d);
                }
            }
            let hint = match result {
                Ty::NEVER | Ty::ERROR => expected,
                _ => Some(result),
            };
            let ty = self.expr_with(arm.body, hint);
            result = self.join(result, ty, self.span(arm.body));
            self.scopes.pop();
        }
        result
    }

    /// E0603 for the head `e` of an arm that doesn't receive.
    fn not_a_recv(&mut self, e: ExprId, label: &str) {
        let d = Diagnostic::error("E0603", "a `select` arm must receive from a channel")
            .primary(self.span(e), label)
            .hint(ARM_HINT);
        self.err(d);
    }
}
