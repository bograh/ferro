//! Lowering of patterns and the expressions that use them: `let`,
//! `match`, `if let` and `while let`.
//!
//! A pattern is lowered to a chain of tests on the matched place. Each
//! test branches to a `fail` block on mismatch; bindings are assigned as
//! the tests pass. Arms are tried in order.

use ferro_sema::LocalId;
use ferro_syntax::ast::{self, Arm, ExprId, PatId, PatKind, PatLit};

use super::FnLowerer;
use crate::fir::*;

impl FnLowerer<'_> {
    pub(super) fn lower_let(&mut self, pat: PatId, init: ExprId) {
        if let PatKind::Binding(_) = self.m.pat(pat).kind
            && !self.t.pat_variant.contains_key(&pat)
        {
            // Common case: evaluate straight into the new variable.
            let local = self.local_for(self.t.pat_local[&pat]);
            self.lower_into(&local, init);
            return;
        }
        let tmp = self.temp(self.t.ty(init));
        self.lower_into(&tmp, init);
        // The pattern is irrefutable, so it needs no tests.
        self.match_pat(pat, tmp, None);
    }

    pub(super) fn lower_match(&mut self, dest: &Place, scrut: ExprId, arms: &[Arm]) {
        let place = self.place_of(scrut);
        let join = self.new_block();
        for arm in arms {
            let next = self.new_block();
            self.match_pat(arm.pat, place.clone(), Some(next));
            if let Some(guard) = arm.guard {
                let cond = self.operand(guard);
                let body_bb = self.new_block();
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb: body_bb,
                    else_bb: next,
                });
                self.switch_to(body_bb);
            }
            self.lower_into(dest, arm.body);
            self.goto(join);
            self.switch_to(next);
        }
        // No arm matched. The type checker proves this can't happen; if it
        // does, `Unreachable` panics.
        self.terminate(Terminator::Unreachable);
        self.switch_to(join);
    }

    pub(super) fn lower_if_let(
        &mut self,
        dest: &Place,
        pat: PatId,
        scrut: ExprId,
        then: &ast::Block,
        els: Option<ExprId>,
    ) {
        let place = self.place_of(scrut);
        let else_bb = self.new_block();
        let join = self.new_block();
        self.match_pat(pat, place, Some(else_bb));
        self.lower_block_into(dest, then);
        self.goto(join);
        self.switch_to(else_bb);
        match els {
            Some(els) => self.lower_into(dest, els),
            None => self.assign_unit(dest, then.span),
        }
        self.goto(join);
        self.switch_to(join);
    }

    pub(super) fn lower_while_let(
        &mut self,
        dest: &Place,
        span: ferro_diag::Span,
        pat: PatId,
        scrut: ExprId,
        body: &ast::Block,
    ) {
        let head = self.new_block();
        let exit = self.new_block();
        self.goto(head);
        self.switch_to(head);
        let place = self.place_of(scrut);
        self.match_pat(pat, place, Some(exit));
        self.loops.push(super::LoopFrame {
            break_bb: exit,
            continue_bb: head,
            dest: None,
        });
        let tmp = self.temp(Ty::UNIT);
        self.lower_block_into(&tmp, body);
        self.loops.pop();
        self.goto(head);
        self.switch_to(exit);
        self.assign_unit(dest, span);
    }

    /// The FIR local for a sema local, created on first use. The
    /// alternatives of an or-pattern share their locals.
    fn local_for(&mut self, id: LocalId) -> Place {
        if let Some(&local) = self.local_map.get(&id) {
            return Place::local(local);
        }
        let info = self.t.local(id);
        let name = self.interner.get(info.name).to_string();
        let local = self.new_local(info.ty, Some(name));
        self.local_map.insert(id, local);
        Place::local(local)
    }

    fn place_ty(&self, place: &Place) -> Ty {
        place
            .proj
            .iter()
            .fold(self.locals[place.local.0 as usize].ty, |ty, p| {
                project_ty(&self.t.tcx, ty, *p).expect("pattern place checked by sema")
            })
    }

    /// Branches to a new block if `rvalue` is true and to `fail` otherwise,
    /// then continues in the new block. Without `fail` (an irrefutable
    /// pattern), emits nothing.
    fn test(&mut self, rvalue: Rvalue, fail: Option<BlockId>, span: ferro_diag::Span) {
        let Some(fail) = fail else {
            return;
        };
        let cond = self.temp(Ty::BOOL);
        self.assign(&cond, rvalue, span);
        let then_bb = self.new_block();
        self.terminate(Terminator::Branch {
            cond: Operand::Copy(cond),
            then_bb,
            else_bb: fail,
        });
        self.switch_to(then_bb);
    }

    /// Tests `pat` against `place`, jumping to `fail` if it doesn't match,
    /// and assigns its bindings. Continues in the block where it matched.
    /// `fail` is `None` for irrefutable patterns, which need no tests.
    fn match_pat(&mut self, pat: PatId, mut place: Place, fail: Option<BlockId>) {
        let span = self.m.pat(pat).span;
        let kind = &self.m.pat(pat).kind;
        let variant = self.t.pat_variant.get(&pat).copied();
        let structural = !matches!(kind, PatKind::Wild | PatKind::Binding(_)) || variant.is_some();
        if structural {
            // Match through references, as the type checker did.
            while self.t.tcx.pointee(self.place_ty(&place)).is_some() {
                place = place.project(Proj::Deref);
            }
        }
        match kind {
            PatKind::Wild => {}
            PatKind::Binding(_) if variant.is_none() => {
                let local = self.local_for(self.t.pat_local[&pat]);
                let local_ty = self.place_ty(&local);
                let rvalue = match self.t.tcx.pointee(local_ty) {
                    // A binding that borrows a non-Copy value it reached
                    // through a reference.
                    Some((_, is_mut)) if self.t.tcx.pointee(self.place_ty(&place)).is_none() => {
                        Rvalue::Ref(is_mut, place)
                    }
                    _ => Rvalue::Use(Operand::Copy(place)),
                };
                self.assign(&local, rvalue, span);
            }
            PatKind::Binding(_) | PatKind::Variant { .. } => {
                let vi = variant.expect("variant resolved by sema");
                if fail.is_some() {
                    let disc = self.temp(Ty::U32);
                    self.assign(&disc, Rvalue::Discriminant(place.clone()), span);
                    let expected = Operand::Const(Const::Int(vi as i128), Ty::U32);
                    self.test(
                        Rvalue::Binary(BinOp::Eq, Operand::Copy(disc), expected),
                        fail,
                        span,
                    );
                }
                if let PatKind::Variant {
                    args: Some(args), ..
                } = kind
                {
                    for (i, sub) in args.iter().enumerate() {
                        let field = place.project(Proj::VariantField {
                            variant: vi,
                            field: i as u32,
                        });
                        self.match_pat(*sub, field, fail);
                    }
                }
            }
            PatKind::Tuple(elems) => {
                for (i, sub) in elems.iter().enumerate() {
                    self.match_pat(*sub, place.project(Proj::Field(i as u32)), fail);
                }
            }
            PatKind::Struct { fields, .. } => {
                let ty = self.place_ty(&place);
                for f in fields {
                    let i = self.field_index(ty, f.name.sym);
                    self.match_pat(f.pat, place.project(Proj::Field(i)), fail);
                }
            }
            PatKind::Lit(lit) => {
                let c = self.pat_const(*lit, pat);
                self.test(
                    Rvalue::Binary(BinOp::Eq, Operand::Copy(place), c),
                    fail,
                    span,
                );
            }
            PatKind::Range(lo, hi) => {
                let (lo, hi) = (self.pat_const(*lo, pat), self.pat_const(*hi, pat));
                self.test(
                    Rvalue::Binary(BinOp::Ge, Operand::Copy(place.clone()), lo),
                    fail,
                    span,
                );
                self.test(
                    Rvalue::Binary(BinOp::Le, Operand::Copy(place), hi),
                    fail,
                    span,
                );
            }
            PatKind::Or(alts) => {
                // Each alternative but the last falls through to the next
                // one; the last falls through to `fail`.
                let matched = self.new_block();
                let (last, rest) = alts.split_last().unwrap();
                // Even when the whole pattern can't fail, we must find out
                // which alternative matched to bind from the right place.
                let fail = fail.unwrap_or_else(|| self.new_block());
                for alt in rest {
                    let next = self.new_block();
                    self.match_pat(*alt, place.clone(), Some(next));
                    self.goto(matched);
                    self.switch_to(next);
                }
                self.match_pat(*last, place, Some(fail));
                self.goto(matched);
                self.switch_to(matched);
            }
        }
    }

    fn pat_const(&self, lit: PatLit, pat: PatId) -> Operand {
        let ty = self.t.pat_ty(pat);
        let c = match lit {
            PatLit::Int(v) => Const::Int(v),
            PatLit::Char(c) => Const::Char(c),
            PatLit::Bool(b) => Const::Bool(b),
        };
        Operand::Const(c, ty)
    }
}
