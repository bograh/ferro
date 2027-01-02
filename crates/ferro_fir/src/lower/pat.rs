//! Lowering of patterns and the expressions that use them: `let`,
//! `match`, `if let` and `while let`.
//!
//! A pattern is lowered to a chain of tests on the matched place. Each
//! test branches to a `fail` block on mismatch; bindings are assigned as
//! the tests pass. Arms are tried in order.
//!
//! Bindings are assigned bitwise (`Operand::Copy` of the matched part),
//! even for values that aren't Copy. If a pattern binds such a value, the
//! arm takes the scrutinee apart: once the arm is definitely taken (after
//! its guard), the parts of the scrutinee that no binding took (its
//! *residue*: what `_` and `..` matched) are dropped, and a `Consume` of
//! the scrutinee marks it as moved. A part whose type implements `Drop` is
//! never taken apart: if no binding took it whole, all of it is residue,
//! even if the pattern looks inside to copy a number.

use ferro_diag::Span;
use ferro_sema::LocalId;
use ferro_syntax::ast::{self, Arm, ExprId, PatId, PatKind, PatLit};

use super::{FnLowerer, ScopeKind};
use crate::fir::*;

/// Called once a pattern has matched, in the matched block, with the
/// block to go to if a guard fails and the residue of the scrutinee. It
/// must end the block.
type OnMatch<'k, 'a> = dyn FnMut(&mut FnLowerer<'a>, Option<BlockId>, &[Place]) + 'k;

impl<'a> FnLowerer<'a> {
    pub(super) fn lower_let(&mut self, pat: PatId, init: ExprId) {
        if let PatKind::Binding(..) = self.m.pat(pat).kind
            && !self.t.pat_variant.contains_key(&pat)
        {
            // Common case: evaluate straight into the new variable.
            let local = self.local_for(self.t.pat_local[&pat]);
            self.lower_into(&local, init);
            return;
        }
        // Like a one-arm `match`: a place is matched where it is.
        let place = self.place_of(init);
        if self.is_for_never(pat) {
            self.diverge(Terminator::Unreachable);
            return;
        }
        // The pattern is irrefutable, so it needs no tests.
        self.match_and_take(pat, place, None);
    }

    /// Whether `pat` takes apart a value of type `!`, which is allowed in
    /// `let (a, b) = panic("..")`. Its parts have no types, so neither the
    /// match nor the code that uses its variables can be lowered. Neither
    /// ever runs.
    pub(super) fn is_for_never(&self, pat: PatId) -> bool {
        // In a program without errors, only such a pattern has this type.
        self.t.pat_ty(pat) == Ty::ERROR
            || match &self.m.pat(pat).kind {
                PatKind::Tuple(subs) | PatKind::Or(subs) => {
                    subs.iter().any(|&p| self.is_for_never(p))
                }
                PatKind::Variant { args, .. } => {
                    args.iter().flatten().any(|&p| self.is_for_never(p))
                }
                PatKind::Struct { fields, .. } => fields.iter().any(|f| self.is_for_never(f.pat)),
                PatKind::Wild | PatKind::Binding(..) | PatKind::Lit(_) | PatKind::Range(..) => {
                    false
                }
            }
    }

    /// Whether `pat` moves parts of the scrutinee into its bindings.
    fn is_moving(&self, pat: PatId) -> bool {
        self.t.moving_binding(self.m, pat).is_some()
    }

    /// Tests `pat` against `place`, jumping to `fail` on mismatch, and
    /// assigns its bindings. If the pattern moves, the scrutinee is then
    /// taken: its residue is dropped and it is consumed. Continues in the
    /// block where it matched.
    pub(super) fn match_and_take(&mut self, pat: PatId, place: Place, fail: Option<BlockId>) {
        if !self.is_moving(pat) {
            self.match_pat(pat, place, fail);
            return;
        }
        // Each alternative of an or-pattern may leave a different residue,
        // so each takes the scrutinee on its own path, then they join.
        let join = self.has_or(pat).then(|| self.new_block());
        let span = self.m.pat(pat).span;
        let scrut = place.clone();
        self.match_pats_then(vec![(pat, place)], fail, &mut |s, _, residue| {
            s.take(&scrut, residue, span);
            if let Some(join) = join {
                s.goto(join);
            }
        });
        if let Some(join) = join {
            self.switch_to(join);
        }
    }

    /// Whether `pat` contains an or-pattern.
    fn has_or(&self, pat: PatId) -> bool {
        match &self.m.pat(pat).kind {
            PatKind::Or(_) => true,
            PatKind::Tuple(subs) => subs.iter().any(|&p| self.has_or(p)),
            PatKind::Variant { args, .. } => args.iter().flatten().any(|&p| self.has_or(p)),
            PatKind::Struct { fields, .. } => fields.iter().any(|f| self.has_or(f.pat)),
            PatKind::Wild | PatKind::Binding(..) | PatKind::Lit(_) | PatKind::Range(..) => false,
        }
    }

    /// Takes the scrutinee `place` apart after a moving pattern matched:
    /// drops its `residue`, then consumes it.
    fn take(&mut self, place: &Place, residue: &[Place], span: Span) {
        assert!(
            place.proj.is_empty(),
            "sema allows moving patterns only on whole variables"
        );
        for r in residue {
            self.drop_place(r.clone(), span);
        }
        self.push(StatementKind::Consume(place.clone()), span);
    }

    pub(super) fn lower_match(&mut self, dest: &Place, scrut: ExprId, arms: &[Arm]) {
        let place = self.place_of(scrut);
        if arms.iter().any(|a| self.is_for_never(a.pat)) {
            self.diverge(Terminator::Unreachable);
            return;
        }
        let join = self.new_block();
        for arm in arms {
            let next = self.new_block();
            // The arm's bindings and its body's temporaries.
            self.push_scope(ScopeKind::Vars);
            match arm.guard {
                None => self.match_and_take(arm.pat, place.clone(), Some(next)),
                Some(guard) => {
                    // The guard runs once per alternative of an or-pattern
                    // that matches; if it fails, the next alternative is
                    // tried, as in Rust. The body is lowered once.
                    let body_bb = self.new_block();
                    let moving = self.is_moving(arm.pat);
                    let span = self.m.pat(arm.pat).span;
                    let todo = vec![(arm.pat, place.clone())];
                    self.match_pats_then(todo, Some(next), &mut |s, fail, residue| {
                        s.scopes.last_mut().unwrap().suspended = true;
                        let cond = s.scoped_operand(guard);
                        s.scopes.last_mut().unwrap().suspended = false;
                        let then_bb = if moving { s.new_block() } else { body_bb };
                        s.terminate(Terminator::Branch {
                            cond,
                            then_bb,
                            else_bb: fail.expect("a match arm can fail"),
                        });
                        if moving {
                            s.switch_to(then_bb);
                            s.take(&place, residue, span);
                            s.goto(body_bb);
                        }
                    });
                    self.switch_to(body_bb);
                }
            }
            self.lower_into(dest, arm.body);
            self.pop_scope(self.m.expr(arm.body).span);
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
        if self.is_for_never(pat) {
            self.diverge(Terminator::Unreachable);
            return;
        }
        let else_bb = self.new_block();
        let join = self.new_block();
        self.push_scope(ScopeKind::Vars);
        self.match_and_take(pat, place, Some(else_bb));
        self.lower_block_into(dest, then);
        self.pop_scope(then.span);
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
        // Each iteration has its own scrutinee temporaries and bindings,
        // dropped at its end or when the pattern stops matching.
        let scope_depth = self.scopes.len();
        self.push_scope(ScopeKind::Vars);
        let place = self.place_of(scrut);
        if self.is_for_never(pat) {
            self.pop_scope(span);
            self.diverge(Terminator::Unreachable);
            return;
        }
        // When the pattern fails, only these are set.
        let temps = self.scopes.last().unwrap().locals.clone();
        let fail = if temps.is_empty() {
            exit
        } else {
            self.new_block()
        };
        self.match_and_take(pat, place, Some(fail));
        self.loops.push(super::LoopFrame {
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
        if !temps.is_empty() {
            self.switch_to(fail);
            for t in temps.into_iter().rev() {
                self.drop_place(Place::local(t), span);
            }
            self.goto(exit);
        }
        self.switch_to(exit);
        self.assign_unit(dest, span);
    }

    /// The FIR local for a sema local, created on first use and dropped
    /// at the end of the innermost variable scope. The alternatives of an
    /// or-pattern share their locals.
    fn local_for(&mut self, id: LocalId) -> Place {
        if let Some(place) = self.local_map.get(&id) {
            return place.clone();
        }
        self.variable(id)
    }

    pub(super) fn place_ty(&self, place: &Place) -> Ty {
        place
            .proj
            .iter()
            .fold(self.locals[place.local.0 as usize].ty, |ty, p| {
                project_ty(self.tcx, ty, *p).expect("pattern place checked by sema")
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
    pub(super) fn match_pat(&mut self, pat: PatId, place: Place, fail: Option<BlockId>) {
        let place = self.pat_place(pat, place);
        let PatKind::Or(alts) = &self.m.pat(pat).kind else {
            for (sub, place) in self.match_head(pat, place, fail) {
                self.match_pat(sub, place, fail);
            }
            return;
        };
        // Each alternative but the last falls through to the next one; the
        // last falls through to `fail`.
        let matched = self.new_block();
        let (last, rest) = alts.split_last().unwrap();
        // Even when the whole pattern can't fail, we must find out which
        // alternative matched to bind from the right place.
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

    /// Tests the patterns in `todo` (a stack: the last entry is tested
    /// first) and calls `on_match` in each block where all of them matched.
    /// Unlike `match_pat`, the alternatives of an or-pattern don't join:
    /// each one continues with the rest of the patterns and its own call
    /// to `on_match`, whose `fail` block tries the next alternative.
    /// `residue` collects the parts of the scrutinee that `_` and `..`
    /// matched, for `on_match`.
    fn match_pats_then(
        &mut self,
        todo: Vec<(PatId, Place)>,
        fail: Option<BlockId>,
        on_match: &mut OnMatch<'_, 'a>,
    ) {
        let todo = todo.into_iter().map(|(p, place)| (p, place, false));
        self.match_pats_then_with(todo.collect(), vec![], fail, on_match);
    }

    /// The `bool` in `todo` says whether the place is inside a value that
    /// is in `residue` already.
    fn match_pats_then_with(
        &mut self,
        mut todo: Vec<(PatId, Place, bool)>,
        mut residue: Vec<Place>,
        fail: Option<BlockId>,
        on_match: &mut OnMatch<'_, 'a>,
    ) {
        while let Some((pat, place, mut covered)) = todo.pop() {
            let place = self.pat_place(pat, place);
            if let PatKind::Or(alts) = &self.m.pat(pat).kind {
                let (last, rest) = alts.split_last().unwrap();
                for alt in rest {
                    let next = self.new_block();
                    let mut alt_todo = todo.clone();
                    alt_todo.push((*alt, place.clone(), covered));
                    self.match_pats_then_with(alt_todo, residue.clone(), Some(next), on_match);
                    self.switch_to(next);
                }
                todo.push((*last, place, covered));
                continue;
            }
            if !covered {
                covered = self.residue(pat, &place, &mut residue);
            }
            let subs = self.match_head(pat, place, fail).into_iter().rev();
            todo.extend(subs.map(|(p, place)| (p, place, covered)));
        }
        on_match(self, fail, &residue);
    }

    /// Adds the parts of `place` that the head of `pat` matches without
    /// binding and that need dropping: all of it for `_`, or if its type
    /// implements `Drop`, and the fields left out by `..`. Returns whether
    /// that is all of `place`.
    fn residue(&self, pat: PatId, place: &Place, out: &mut Vec<Place>) -> bool {
        let ty = self.place_ty(place);
        let binds = matches!(self.m.pat(pat).kind, PatKind::Binding(..))
            && !self.t.pat_variant.contains_key(&pat);
        if self.tcx.has_drop_impl(ty) && !binds {
            out.push(place.clone());
            return true;
        }
        match &self.m.pat(pat).kind {
            PatKind::Wild if self.tcx.needs_drop(ty) => out.push(place.clone()),
            PatKind::Struct {
                fields, rest: true, ..
            } => {
                let (_, def) = self.tcx.adt_of(ty).expect("struct pattern on a struct");
                for (i, fd) in def.fields().iter().enumerate() {
                    if self.tcx.needs_drop(fd.ty) && !fields.iter().any(|f| f.name.sym == fd.sym) {
                        out.push(place.project(Proj::Field(i as u32)));
                    }
                }
            }
            _ => {}
        }
        false
    }

    /// `place`, dereferenced as far as `pat` matches through references,
    /// as the type checker did.
    fn pat_place(&self, pat: PatId, mut place: Place) -> Place {
        let kind = &self.m.pat(pat).kind;
        let variant = self.t.pat_variant.contains_key(&pat);
        let structural = !matches!(kind, PatKind::Wild | PatKind::Binding(..)) || variant;
        if structural {
            while self.tcx.pointee(self.place_ty(&place)).is_some() {
                place = place.project(Proj::Deref);
            }
        }
        place
    }

    /// Tests the outermost part of `pat` (not an or-pattern) against
    /// `place`, jumping to `fail` on mismatch, and assigns a binding.
    /// Returns the sub-patterns still to match, with their places.
    fn match_head(
        &mut self,
        pat: PatId,
        place: Place,
        fail: Option<BlockId>,
    ) -> Vec<(PatId, Place)> {
        let span = self.m.pat(pat).span;
        let kind = &self.m.pat(pat).kind;
        let variant = self.t.pat_variant.get(&pat).copied();
        match kind {
            PatKind::Wild => vec![],
            PatKind::Binding(..) if variant.is_none() => {
                let local = self.local_for(self.t.pat_local[&pat]);
                let local_ty = self.place_ty(&local);
                let rvalue = match self.tcx.pointee(local_ty) {
                    // A binding that borrows a non-Copy value it reached
                    // through a reference.
                    Some((_, is_mut)) if self.tcx.pointee(self.place_ty(&place)).is_none() => {
                        Rvalue::Ref(is_mut, place)
                    }
                    _ => Rvalue::Use(Operand::Copy(place)),
                };
                self.assign(&local, rvalue, span);
                vec![]
            }
            PatKind::Binding(..) | PatKind::Variant { .. } => {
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
                match kind {
                    PatKind::Variant {
                        args: Some(args), ..
                    } => args
                        .iter()
                        .enumerate()
                        .map(|(i, sub)| {
                            let field = place.project(Proj::VariantField {
                                variant: vi,
                                field: i as u32,
                            });
                            (*sub, field)
                        })
                        .collect(),
                    _ => vec![],
                }
            }
            PatKind::Tuple(elems) => elems
                .iter()
                .enumerate()
                .map(|(i, sub)| (*sub, place.project(Proj::Field(i as u32))))
                .collect(),
            PatKind::Struct { fields, .. } => {
                let ty = self.place_ty(&place);
                fields
                    .iter()
                    .map(|f| {
                        let i = self.field_index(ty, f.name.sym);
                        (f.pat, place.project(Proj::Field(i)))
                    })
                    .collect()
            }
            PatKind::Lit(lit) => {
                let c = self.pat_const(*lit, pat);
                self.test(
                    Rvalue::Binary(BinOp::Eq, Operand::Copy(place), c),
                    fail,
                    span,
                );
                vec![]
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
                vec![]
            }
            PatKind::Or(_) => unreachable!("or-patterns are handled by the caller"),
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
