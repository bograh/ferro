//! Lowering of the methods of `Vec`.

use ferro_diag::Span;
use ferro_syntax::ast::{ExprId, ReceiverKind};

use super::FnLowerer;
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// `recv.m(args)`: a call with a reference to the receiver, borrowed
    /// where it is, then the arguments. Sema made the reference type when
    /// it checked the call.
    pub(super) fn lower_vec_method(
        &mut self,
        dest: &Place,
        m: VecMethod,
        recv: ExprId,
        args: &[ExprId],
        span: Span,
    ) {
        let vec_ty = self.t.tcx.auto_deref(self.t.ty(recv));
        let mutable = m.receiver() == ReceiverKind::RefMut;
        let param = self
            .t
            .tcx
            .lookup(&TyKind::Ref(mutable, vec_ty))
            .expect("made by sema");
        let mut ops = vec![self.borrowed_receiver(recv, param)];
        ops.extend(self.operands(args));
        self.emit_call(dest, Callee::Vec(m), ops, span);
    }
}
