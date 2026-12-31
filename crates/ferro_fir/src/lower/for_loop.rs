//! Lowering of `for` loops.
//!
//! Both kinds of loop count a hidden counter up to an end value. The
//! start and end are computed once, before the first iteration:
//!
//! - `for x in lo..hi`: the counter starts at `lo` and stops at `hi`;
//!   the loop variable gets its value.
//! - `for x in &v`: the counter is an index that starts at 0 and stops
//!   at the length `v` had when the loop started, and the loop variable
//!   is `&v[i]` (or `&mut v[i]`). Sema keeps `v` borrowed for the whole
//!   loop (E0304), so its length can't change and the index is always in
//!   bounds.
//!
//! The counter goes up as soon as the loop variable is bound, so
//! `continue` jumps straight back to the test. It only goes up while it
//! is below the end, so it never passes the largest value of its type:
//! `250..255` on `u8` stops at 255 without overflowing.
//!
//! The temporaries of the target (the vector in `&s.chars()`) are in a
//! scope around the whole loop, so they are dropped after it; `break`
//! and `continue` leave them alone, and `return` drops them. Each
//! iteration's bindings and temporaries are dropped at its end.

use ferro_diag::Span;
use ferro_syntax::ast::{self, ExprId, ExprKind, ForTarget, PatId};

use super::{FnLowerer, LoopFrame, ScopeKind};
use crate::fir::*;

/// A loop's state, set up before the first iteration.
struct Start {
    /// The counter, holding its first value.
    counter: Place,
    /// The value at which the loop stops.
    end: Operand,
    items: Items,
    /// The target's span, for the loop's own statements.
    span: Span,
}

/// Where the loop variable comes from, given the counter.
enum Items {
    /// The counter's value.
    Range,
    /// A reference to the element of `vec` at the counter, of type
    /// `elem_ref` (`&T` or `&mut T`, as `mutable` says).
    Elems {
        vec: Place,
        mutable: bool,
        elem_ref: Ty,
    },
}

impl<'a> FnLowerer<'a> {
    pub(super) fn lower_for(
        &mut self,
        dest: &Place,
        span: Span,
        pat: PatId,
        target: ForTarget,
        body: &ast::Block,
    ) {
        self.push_scope(ScopeKind::Temps);
        if let Some(start) = self.for_start(target) {
            self.for_loop(pat, start, body);
        }
        self.pop_scope(span);
        self.assign_unit(dest, span);
    }

    /// Evaluates the target and sets up the counter. `None` if the target
    /// never produces a value (`for x in return`): it has been lowered,
    /// and there is no loop.
    fn for_start(&mut self, target: ForTarget) -> Option<Start> {
        let never = |s: &Self, e: ExprId| s.t.value_ty(e) == Ty::NEVER;
        match target {
            ForTarget::Range(lo, hi, _) => {
                if never(self, lo) || never(self, hi) {
                    self.temp_of(lo);
                    self.temp_of(hi);
                    return None;
                }
                Some(Start {
                    counter: self.temp_of(lo),
                    end: Operand::Copy(self.temp_of(hi)),
                    items: Items::Range,
                    span: self.m.expr(lo).span.to(self.m.expr(hi).span),
                })
            }
            ForTarget::Expr(e) => {
                if never(self, e) {
                    // `&(return 1)` makes no reference: only its operand
                    // is lowered.
                    let value = match self.m.expr(e).kind {
                        ExprKind::Ref(_, a) => a,
                        _ => e,
                    };
                    self.temp_of(value);
                    return None;
                }
                let span = self.m.expr(e).span;
                // The vector, through every reference and box: `v` for
                // `&v`, `*r` for a reference `r`.
                let vec = match self.m.expr(e).kind {
                    ExprKind::Ref(_, a) => self.deref_place_of(a),
                    _ => self.deref_place_of(e),
                };
                let tcx = &self.tcx;
                let target_ty = self.t.value_ty(e);
                let vec_ty = tcx.auto_deref(target_ty);
                let elem = tcx.vec_elem(vec_ty).expect("sema checked the target");
                let mutable = tcx.deref_mutability(target_ty) == Some(true);
                let elem_ref = tcx
                    .lookup(&TyKind::Ref(mutable, elem))
                    .expect("made by sema");
                let vec_ref = tcx
                    .lookup(&TyKind::Ref(false, vec_ty))
                    .expect("made by sema");
                let r = self.temp(vec_ref);
                self.assign(&r, Rvalue::Ref(false, vec.clone()), span);
                let len = self.temp(Ty::I64);
                let args = vec![Operand::Copy(r)];
                self.emit_call(&len, Callee::Vec(VecMethod::Len), args, span);
                let counter = self.temp(Ty::I64);
                let zero = Operand::Const(Const::Int(0), Ty::I64);
                self.assign(&counter, Rvalue::Use(zero), span);
                Some(Start {
                    counter,
                    end: Operand::Copy(len),
                    items: Items::Elems {
                        vec,
                        mutable,
                        elem_ref,
                    },
                    span,
                })
            }
        }
    }

    /// The loop itself: test the counter, bind the loop variable, step
    /// the counter, run the body.
    fn for_loop(&mut self, pat: PatId, start: Start, body: &ast::Block) {
        let Start {
            counter,
            end,
            items,
            span,
        } = start;
        let head = self.new_block();
        let body_bb = self.new_block();
        let exit = self.new_block();
        self.goto(head);
        self.switch_to(head);
        let cond = self.temp(Ty::BOOL);
        let test = Rvalue::Binary(BinOp::Lt, Operand::Copy(counter.clone()), end);
        self.assign(&cond, test, span);
        self.terminate(Terminator::Branch {
            cond: Operand::Copy(cond),
            then_bb: body_bb,
            else_bb: exit,
        });
        self.switch_to(body_bb);
        // Each iteration has its own bindings and temporaries.
        let scope_depth = self.scopes.len();
        self.push_scope(ScopeKind::Vars);
        let item = match items {
            Items::Range => counter.clone(),
            Items::Elems {
                vec,
                mutable,
                elem_ref,
            } => {
                let item = self.temp(elem_ref);
                let elem = vec.project(Proj::Index(counter.local));
                self.assign(&item, Rvalue::Ref(mutable, elem), span);
                item
            }
        };
        self.match_pat(pat, item, None);
        let one = Operand::Const(Const::Int(1), self.place_ty(&counter));
        let step = Rvalue::Binary(BinOp::Add, Operand::Copy(counter.clone()), one);
        self.assign(&counter, step, span);
        self.loops.push(LoopFrame {
            break_bb: exit,
            continue_bb: head,
            dest: None,
            scope_depth,
        });
        let tmp = self.temp(Ty::UNIT);
        self.lower_block_into(&tmp, body);
        self.loops.pop();
        self.pop_scope(body.span);
        self.goto(head);
        self.switch_to(exit);
    }
}
