//! Lowering of the methods of `Sender` and `Receiver`.

use ferro_diag::Span;
use ferro_syntax::ast::ExprId;

use super::FnLowerer;
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// `recv.m(args)`: a call with a reference to the handle, borrowed
    /// where it is, then the arguments. Sema made the reference type when
    /// it checked the call.
    pub(super) fn lower_chan_method(
        &mut self,
        dest: &Place,
        m: ChanMethod,
        recv: ExprId,
        args: &[ExprId],
        span: Span,
    ) {
        let handle = self.tcx.auto_deref(self.t.value_ty(recv));
        let param = (self.t.tcx)
            .lookup(&TyKind::Ref(false, handle))
            .expect("made by sema");
        let mut ops = vec![self.borrowed_receiver(recv, param)];
        if args.iter().any(|&a| self.t.value_ty(a) == Ty::NEVER) {
            // `tx.send(return)`: nothing is sent.
            for &a in args {
                self.temp_of(a);
            }
            return;
        }
        ops.extend(self.operands(args));
        let at = self.m.expr(recv).span;
        self.emit_call(dest, Callee::Chan(m, at), ops, span);
    }
}
