//! Lowering of `for` loops.
//!
//! Loops over a range or a reference to a vector count a hidden counter
//! up to an end value. The start and end are computed once, before the
//! first iteration:
//!
//! - `for x in lo..hi`: the counter starts at `lo` and stops at `hi`;
//!   the loop variable gets its value.
//! - `for x in lo..=hi`: the same, but a flag says whether there is one
//!   more value. It starts as `lo <= hi`, and each step sets it to
//!   `counter < hi` before the counter goes up, so the counter never goes
//!   past `hi`: `250..=255` on `u8` ends without overflowing.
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
//! The other loops ask for an `Option` at the top of each iteration and
//! stop at `None`, as a `while let Some(x) = ...` does:
//!
//! - `for x in v`: the vector is moved into a temporary and reversed, and
//!   each iteration pops its last element. A `break`, `return` or `?`
//!   leaves the elements not reached in the temporary, which is dropped
//!   with the loop's other temporaries, once.
//! - `for x in rx` and `for x in &rx`: each iteration receives. By value,
//!   the receiver is moved into a temporary, dropped after the loop.
//!
//! The temporaries of the target (the vector in `&s.chars()`) are in a
//! scope around the whole loop, so they are dropped after it; `break`
//! and `continue` leave them alone, and `return` drops them. Each
//! iteration's bindings and temporaries are dropped at its end.

use ferro_diag::Span;
use ferro_sema::{BuiltinEnum, ForKind};
use ferro_syntax::ast::{self, ExprId, ExprKind, ForTarget, PatId};

use super::{FnLowerer, LoopFrame, ScopeKind};
use crate::fir::*;

/// A loop's state, set up before the first iteration.
struct Start {
    /// The counter, holding its first value.
    counter: Place,
    /// The value at which the loop stops.
    end: Operand,
    /// For `lo..=hi`: whether there is another value, which starts as
    /// `lo <= hi`. The loop stops at `hi` without passing it.
    more: Option<Place>,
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

/// A loop that asks for an `Option` at the top of each iteration.
struct Next {
    /// What it asks.
    source: Source,
    /// The `Option[T]` it gets, of type `opt`.
    opt: Ty,
    /// The type of the loop variable, `T`.
    elem: Ty,
    span: Span,
}

enum Source {
    /// Pops the last element of the vector, which is reversed.
    Pop(Place),
    /// Receives through the reference to a `Receiver` at the place. `at` is
    /// the receiver as written, for the report of a deadlock.
    Recv(Place, Span),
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
        let kind = match target {
            ForTarget::Expr(e) => self.t.for_targets.get(&e).copied(),
            ForTarget::Range(..) => None,
        };
        match (target, kind) {
            (
                ForTarget::Expr(e),
                Some(kind @ (ForKind::Vec | ForKind::Recv | ForKind::RecvRef)),
            ) => {
                if let Some(next) = self.next_start(e, kind) {
                    self.next_loop(pat, next, body);
                }
            }
            _ => {
                if let Some(start) = self.for_start(target) {
                    self.for_loop(pat, start, body);
                }
            }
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
            ForTarget::Range(lo, hi, inclusive) => {
                if never(self, lo) || never(self, hi) {
                    self.temp_of(lo);
                    self.temp_of(hi);
                    return None;
                }
                let span = self.m.expr(lo).span.to(self.m.expr(hi).span);
                let counter = self.temp_of(lo);
                let end = self.temp_of(hi);
                let more = inclusive.then(|| {
                    let more = self.temp(Ty::BOOL);
                    let first = Rvalue::Binary(
                        BinOp::Le,
                        Operand::Copy(counter.clone()),
                        Operand::Copy(end.clone()),
                    );
                    self.assign(&more, first, span);
                    more
                });
                Some(Start {
                    counter,
                    end: Operand::Copy(end),
                    more,
                    items: Items::Range,
                    span,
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
                    more: None,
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
            more,
            items,
            span,
        } = start;
        let head = self.new_block();
        let body_bb = self.new_block();
        let exit = self.new_block();
        self.goto(head);
        self.switch_to(head);
        let cond = match &more {
            Some(more) => more.clone(),
            None => {
                let cond = self.temp(Ty::BOOL);
                let test = Rvalue::Binary(BinOp::Lt, Operand::Copy(counter.clone()), end.clone());
                self.assign(&cond, test, span);
                cond
            }
        };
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
        match more {
            // There is another value only below `hi`, and only then does
            // the counter go up.
            Some(more) => {
                let test = Rvalue::Binary(BinOp::Lt, Operand::Copy(counter.clone()), end);
                self.assign(&more, test, span);
                let step_bb = self.new_block();
                let run = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: Operand::Copy(more),
                    then_bb: step_bb,
                    else_bb: run,
                });
                self.switch_to(step_bb);
                self.assign(&counter, step, span);
                self.goto(run);
                self.switch_to(run);
            }
            None => self.assign(&counter, step, span),
        }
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

    /// Sets up a loop over a vector by value or a receiver. `None` if the
    /// target never produces a value.
    fn next_start(&mut self, e: ExprId, kind: ForKind) -> Option<Next> {
        let span = self.m.expr(e).span;
        if self.t.value_ty(e) == Ty::NEVER {
            let value = match self.m.expr(e).kind {
                ExprKind::Ref(_, a) => a,
                _ => e,
            };
            self.temp_of(value);
            return None;
        }
        let target_ty = self.t.value_ty(e);
        match kind {
            ForKind::Vec => {
                let vec = self.owned_temp(e);
                let elem = self
                    .tcx
                    .vec_elem(target_ty)
                    .expect("sema checked the target");
                let r = self.vec_mut_ref(&vec, target_ty, span);
                let unit = self.temp(Ty::UNIT);
                self.emit_call(&unit, Callee::Vec(VecMethod::Reverse), vec![r], span);
                Some(Next {
                    source: Source::Pop(vec),
                    opt: self.tcx.option(elem),
                    elem,
                    span,
                })
            }
            ForKind::Recv | ForKind::RecvRef => {
                let (handle, at) = if kind == ForKind::Recv {
                    (self.owned_temp(e), span)
                } else {
                    // The receiver, through every reference and box.
                    let a = match self.m.expr(e).kind {
                        ExprKind::Ref(_, a) => a,
                        _ => e,
                    };
                    (self.deref_place_of(a), self.m.expr(a).span)
                };
                let rx_ty = self.tcx.auto_deref(target_ty);
                let (_, elem) = self.tcx.chan_of(rx_ty).expect("sema checked the target");
                let rx_ref = (self.tcx)
                    .lookup(&TyKind::Ref(false, rx_ty))
                    .expect("made by sema");
                let r = self.temp(rx_ref);
                self.assign(&r, Rvalue::Ref(false, handle), span);
                Some(Next {
                    source: Source::Recv(r, at),
                    opt: self.tcx.option(elem),
                    elem,
                    span,
                })
            }
            ForKind::VecRef => unreachable!("a loop with a counter"),
        }
    }

    /// `&mut vec`, a temporary of type `vec_ty`, as an operand.
    fn vec_mut_ref(&mut self, vec: &Place, vec_ty: Ty, span: Span) -> Operand {
        let ty = (self.tcx)
            .lookup(&TyKind::Ref(true, vec_ty))
            .expect("made by sema");
        let r = self.temp(ty);
        self.assign(&r, Rvalue::Ref(true, vec.clone()), span);
        Operand::Copy(r)
    }

    /// The loop over what `next` gives: ask, stop at `None`, bind what a
    /// `Some` holds, run the body.
    fn next_loop(&mut self, pat: PatId, next: Next, body: &ast::Block) {
        let Next {
            source,
            opt,
            elem,
            span,
        } = next;
        let head = self.new_block();
        let body_bb = self.new_block();
        let exit = self.new_block();
        // Assigned at the top of each iteration. The body takes what a
        // `Some` holds, so only a `None` is left in it after the loop.
        let got = self.temp(opt);
        self.goto(head);
        self.switch_to(head);
        match &source {
            Source::Pop(vec) => {
                let vec_ty = self.place_ty(vec);
                let r = self.vec_mut_ref(vec, vec_ty, span);
                self.emit_call(&got, Callee::Vec(VecMethod::Pop), vec![r], span);
            }
            Source::Recv(r, at) => {
                let args = vec![Operand::Copy(r.clone())];
                self.emit_call(&got, Callee::Chan(ChanMethod::Recv, *at), args, span);
            }
        }
        self.branch_on_variant(got.clone(), BuiltinEnum::SOME, body_bb, exit, span);
        self.switch_to(body_bb);
        let scope_depth = self.scopes.len();
        self.push_scope(ScopeKind::Vars);
        let item = self.temp(elem);
        self.take_payload(&item, &got, BuiltinEnum::SOME, span);
        // The item is owned: the pattern takes it apart, or drops it.
        self.match_and_take(pat, item, None);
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
