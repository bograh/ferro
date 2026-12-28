//! Lowering of `panic`, `assert` and `assert_eq`.

use ferro_diag::Span;
use ferro_syntax::ast::ExprId;

use super::FnLowerer;
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// `assert(cond)`: a branch to a panic if `cond` is false. `written` is
    /// where the condition is, in its parentheses.
    pub(super) fn lower_assert(&mut self, dest: &Place, cond: ExprId, written: Span, span: Span) {
        let [cond] = <[Operand; 1]>::try_from(self.operands(&[cond])).unwrap();
        self.panic_unless(dest, cond, PanicMessage::Assert(written), vec![], span);
    }

    /// `assert_eq(a, b)`: compares the values where they are, as `a == b`
    /// does, and shows both if they differ. They are borrowed until then.
    pub(super) fn lower_assert_eq(&mut self, dest: &Place, a: ExprId, b: ExprId, span: Span) {
        let [a, b] = self.compared_operands(a, b);
        let equal = self.temp(Ty::BOOL);
        let test = Rvalue::Binary(BinOp::Eq, a.clone(), b.clone());
        self.assign(&equal, test, span);
        let lit = |text: &str| FmtPiece::Lit(text.to_string());
        let message = PanicMessage::Format(vec![
            lit("assertion failed: `a == b`\n  a: "),
            FmtPiece::Arg { debug: true },
            lit("\n  b: "),
            FmtPiece::Arg { debug: true },
        ]);
        self.panic_unless(dest, Operand::Copy(equal), message, vec![a, b], span);
    }

    /// Goes on, with `()` in `dest`, if `cond` is true.
    fn panic_unless(
        &mut self,
        dest: &Place,
        cond: Operand,
        message: PanicMessage,
        args: Vec<Operand>,
        span: Span,
    ) {
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        self.terminate(Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        });
        self.switch_to(else_bb);
        self.terminate(panic_call(dest, message, args, span));
        self.switch_to(then_bb);
        self.assign_unit(dest, span);
    }
}

/// Ends the program with `message` for the `args`, which are borrowed.
/// Nothing is dropped.
pub(super) fn panic_call(
    dest: &Place,
    message: PanicMessage,
    args: Vec<Operand>,
    span: Span,
) -> Terminator {
    Terminator::Call {
        callee: Callee::Panic { message },
        args,
        dest: dest.clone(),
        target: None,
        span,
    }
}
