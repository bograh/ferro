//! Lowering of `go`, `t.join()` and the functions of `std.time`.
//!
//! The function and its arguments are worked out where `go` stands, from
//! left to right, as for any call; then a `Callee::Go` moves them all into
//! the new goroutine. A closure after `go` is called like one that runs
//! at most once: its environment is its only argument.

use super::*;

impl FnLowerer<'_> {
    /// `go inner` (the expression `e`), with the task written into `dest`.
    pub(super) fn lower_go(&mut self, dest: &Place, e: ExprId, inner: ExprId, span: Span) {
        let (go, args) = match &self.m.expr(inner).kind {
            ExprKind::Closure(_) => {
                let c = self.closure_env(inner);
                let args = c.env.map(Operand::Move).into_iter().collect();
                (GoFn::Fn(c.func, c.args), args)
            }
            ExprKind::Call(callee, args) => match self.t.call_res(self.m, inner, *callee) {
                CallRes::Fn(id) => {
                    let ops = self.operands(args);
                    (GoFn::Fn(id.0 as usize, self.type_args(inner)), ops)
                }
                CallRes::Expr(f) => {
                    // The function moves in after the arguments, as a call
                    // reads it after them.
                    let mut ops = self.stable_operands(args);
                    ops.insert(0, self.spanned_operand(f));
                    (GoFn::Value, ops)
                }
                _ => unreachable!("sema allows only these calls after `go`"),
            },
            ExprKind::MethodCall(recv, _, args) => match self.t.method[&inner] {
                MethodRes::Method(id) => {
                    let mut ops = vec![self.receiver(inner, id, *recv)];
                    ops.extend(self.operands(args));
                    (GoFn::Fn(id.0 as usize, self.type_args(inner)), ops)
                }
                MethodRes::Assoc(id) => {
                    let ops = self.operands(args);
                    (GoFn::Fn(id.0 as usize, self.type_args(inner)), ops)
                }
                _ => unreachable!("sema allows only these calls after `go`"),
            },
            _ => unreachable!("sema allows only calls and closures after `go`"),
        };
        // `go f(return 1)`: no goroutine starts.
        if self.t.ty(e) == Ty::NEVER {
            return;
        }
        self.emit_call(dest, Callee::Go(go), args, span);
    }

    /// `t.join()`.
    pub(super) fn lower_join(&mut self, dest: &Place, recv: ExprId, span: Span) {
        if self.tcx.task_result(self.t.value_ty(recv)).is_none() {
            // `(return 1).join()`.
            self.temp_of(recv);
            return;
        }
        let op = self.operand(recv);
        self.emit_call(dest, Callee::TaskJoin, vec![op], span);
    }

    /// `std.time.sleep_ms(n)` or `std.time.now_ms()`.
    pub(super) fn lower_time(&mut self, dest: &Place, f: TimeFn, args: &[ExprId], span: Span) {
        let ops = self.operands(args);
        self.emit_call(dest, Callee::Time(f), ops, span);
    }
}
