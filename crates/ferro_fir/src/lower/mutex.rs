//! Lowering of the functions of `Mutex`.
//!
//! `m.lock(f)` is three calls: a `Lock` that waits for the mutex and gives
//! a `&mut T`, the call of `f` with it, and an `Unlock`. The mutex is
//! borrowed and the function made before the `Lock`, so the mutex is held
//! exactly while `f` runs. A closure written there is called like one that
//! runs at most once, which it is.

use ferro_diag::Span;
use ferro_syntax::ast::ExprId;

use super::FnLowerer;
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// `Mutex.new(v)`, `Mutex.into_inner(m)` or `recv.lock(f)` (the
    /// expression `e`).
    pub(super) fn lower_mutex_fn(
        &mut self,
        dest: &Place,
        f: MutexFn,
        e: ExprId,
        recv: ExprId,
        args: &[ExprId],
        span: Span,
    ) {
        if f == MutexFn::Lock {
            self.lower_lock(dest, recv, args[0], span);
            return;
        }
        if self.t.value_ty(args[0]) == Ty::NEVER {
            // `Mutex.new(return 3)`: the call never happens.
            self.temp_of(args[0]);
            return;
        }
        let mut op = self.operand(args[0]);
        let op_kind = match f {
            MutexFn::New => {
                // A `fn` in a `Mutex[mut fn(..)]` is one before it goes in:
                // the mutex has the type of its contents.
                let inner = self.tcx.mutex_inner(self.t.ty(e)).expect("a mutex");
                if self.t.value_ty(args[0]) != inner {
                    let tmp = self.temp(inner);
                    self.assign(&tmp, Rvalue::Use(op), span);
                    op = self.read(tmp, inner);
                }
                MutexOp::New
            }
            MutexFn::IntoInner | MutexFn::Lock => MutexOp::IntoInner,
        };
        self.emit_call(dest, Callee::Mutex(op_kind, span), vec![op], span);
    }

    /// `recv.lock(f)`.
    fn lower_lock(&mut self, dest: &Place, recv: ExprId, f: ExprId, span: Span) {
        let mutex = self.tcx.auto_deref(self.t.value_ty(recv));
        let inner = self.tcx.mutex_inner(mutex).expect("a mutex");
        let lookup = |this: &Self, ty| this.t.tcx.lookup(&ty).expect("made by sema");
        let mutex_ref = lookup(self, TyKind::Ref(false, mutex));
        let value_ref = lookup(self, TyKind::Ref(true, inner));
        let r = match self.borrowed_receiver(recv, mutex_ref) {
            Operand::Copy(place) => place,
            op => {
                let tmp = self.temp(mutex_ref);
                self.assign(&tmp, Rvalue::Use(op), span);
                tmp
            }
        };
        if self.t.value_ty(f) == Ty::NEVER {
            // `m.lock(return 3)`: nothing to call.
            self.temp_of(f);
            return;
        }
        let func = self.called_once(f);
        let at = self.m.expr(recv).span;
        let value = self.temp(value_ref);
        let ops = vec![Operand::Copy(r.clone())];
        self.emit_call(&value, Callee::Mutex(MutexOp::Lock, at), ops, span);
        self.call_once(dest, func, vec![Operand::Copy(value)], span);
        let unit = self.temp(Ty::UNIT);
        let ops = vec![Operand::Copy(r)];
        self.emit_call(&unit, Callee::Mutex(MutexOp::Unlock, at), ops, span);
    }
}
