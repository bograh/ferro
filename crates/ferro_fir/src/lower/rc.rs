//! Lowering of the functions of `Rc`.

use ferro_diag::Span;
use ferro_syntax::ast::ExprId;

use super::FnLowerer;
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// `Rc.f(args)`: a call with the arguments as sema checked them. The
    /// types are those of the arguments and of `dest`.
    pub(super) fn lower_rc_fn(&mut self, dest: &Place, f: RcFn, args: &[ExprId], span: Span) {
        if args.iter().any(|&a| self.t.ty(a) == Ty::NEVER) {
            // `Rc.new(return 3)`: the call never happens.
            for &a in args {
                self.temp_of(a);
            }
            return;
        }
        let ops = self.operands(args);
        self.emit_call(dest, Callee::Rc(f), ops, span);
    }
}
