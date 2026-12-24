//! Lowering of the methods of `String` and of `+=` on strings.

use ferro_diag::Span;
use ferro_syntax::ast::{ExprId, ReceiverKind};

use super::FnLowerer;
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// The reference type `&String` (`mutable`: `&mut String`). Sema made
    /// it when it checked the method or the `+=` that needs it.
    fn string_ref(&self, mutable: bool) -> Ty {
        self.t
            .tcx
            .lookup(&TyKind::Ref(mutable, Ty::STRING))
            .expect("made by sema")
    }

    /// `recv.m(args)`: a call to the runtime with a reference to the
    /// receiver, borrowed where it is, then the arguments.
    pub(super) fn lower_string_method(
        &mut self,
        dest: &Place,
        m: StringMethod,
        recv: ExprId,
        args: &[ExprId],
        span: Span,
    ) {
        let param = self.string_ref(m.receiver() == ReceiverKind::RefMut);
        let mut ops = vec![self.borrowed_receiver(recv, param)];
        ops.extend(self.operands(args));
        self.emit_call(dest, Callee::String(m), ops, span);
    }

    /// `lhs += rhs` on strings appends `rhs`, which is only read, to the
    /// string at `lhs`, as `lhs.push_str(&rhs)` does.
    pub(super) fn lower_string_append(&mut self, lhs: ExprId, rhs: ExprId, span: Span) {
        let place = self.place_of(lhs);
        let target = self.temp(self.string_ref(true));
        self.assign(&target, Rvalue::Ref(true, place), span);
        let value = self.place_of(rhs);
        let source = self.temp(self.string_ref(false));
        self.assign(&source, Rvalue::Ref(false, value), span);
        let unit = self.temp(Ty::UNIT);
        let ops = vec![Operand::Copy(target), Operand::Copy(source)];
        self.emit_call(&unit, Callee::String(StringMethod::PushStr), ops, span);
    }
}
