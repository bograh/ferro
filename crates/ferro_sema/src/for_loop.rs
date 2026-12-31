//! `for` loops: over an integer range `a..b` or `a..=b`, over a vector,
//! and over a channel's `Receiver`.
//!
//! - A vector by value is consumed: the loop variable is each element in
//!   turn, moved out, and the vector is used up (E0301 after the loop).
//! - Through a reference (`&v`, `&mut v`, or a reference parameter), the
//!   loop variable is a reference to each element in turn, `&T` or
//!   `&mut T` as the target allows; elements are never copied or moved
//!   out. The vector stays borrowed for the whole body, and the aliasing
//!   check (`own/alias.rs`) enforces that like it does for the bindings of
//!   a `match` on a reference (E0304).
//! - A `Receiver`, by value or through a reference, gives each value
//!   received until the channel is closed and empty. By value, the loop
//!   consumes the handle.
//!
//! Any other target is E0239.

use std::collections::HashMap;

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::{Checker, LoopCx, LoopKind};
use crate::{ChanEnd, ForKind, Ty, TyKind};

impl Checker<'_> {
    /// `for pat in target { body }`, whose value is `()`. The target is
    /// checked outside the scope of the loop variable.
    pub(crate) fn for_expr(&mut self, pat: PatId, target: ForTarget, body: &Block) -> Ty {
        let item = match target {
            ForTarget::Range(lo, hi, _) => self.range_target(lo, hi),
            ForTarget::Expr(e) => self.iter_target(e),
        };
        self.scopes.push(HashMap::new());
        self.bind_pat(pat, item, false);
        if !self.irrefutable(pat, item) {
            let span = self.m.pat(pat).span;
            self.err(
                Diagnostic::error("E0403", "refutable pattern in `for` loop")
                    .primary(span, "this pattern doesn't match every value")
                    .hint(
                        "bind the value with a name, and use `if let` or `match` inside the loop",
                    ),
            );
        }
        self.loops.push(LoopCx {
            kind: LoopKind::For,
            break_ty: None,
            expected: None,
        });
        let ty = self.block(body, Some(Ty::UNIT));
        self.loops.pop();
        self.scopes.pop();
        self.coerce(ty, Ty::UNIT, body.span);
        Ty::UNIT
    }

    /// The range `lo..hi`: both bounds have the same integer type, which
    /// is the type of the loop variable. A number literal takes its type
    /// from the other bound (`0..n` with `n: u8`).
    fn range_target(&mut self, lo: ExprId, hi: ExprId) -> Ty {
        let swapped = self.is_number_literal(lo) && !self.is_number_literal(hi);
        let (first, second) = if swapped { (hi, lo) } else { (lo, hi) };
        let ty = match self.expr(first) {
            Ty::ERROR => {
                self.expr(second);
                return Ty::ERROR;
            }
            // `(return)..n`: the loop never runs; the other bound decides.
            Ty::NEVER => self.expr(second),
            ty => {
                if self.t.tcx.is_int(ty) {
                    self.expect(second, ty);
                } else {
                    self.expr(second);
                }
                ty
            }
        };
        if matches!(ty, Ty::ERROR | Ty::NEVER) || self.t.tcx.is_int(ty) {
            return ty;
        }
        let span = self.span(lo).to(self.span(hi));
        let msg = format!("cannot iterate over a range of `{}`", self.ty_name(ty));
        self.err(
            Diagnostic::error("E0239", msg)
                .primary(span, "the bounds of a range must be integers")
                .hint("loop over an integer range and compute the value from it, or use a `while` loop"),
        );
        Ty::ERROR
    }

    /// A target that isn't a range: a vector or a `Receiver`, by value or
    /// through any number of references and boxes. Records what kind of
    /// loop it is, and makes the types lowering needs.
    fn iter_target(&mut self, e: ExprId) -> Ty {
        let ty = self.expr(e);
        if matches!(ty, Ty::ERROR | Ty::NEVER) {
            return ty;
        }
        let tcx = &mut self.t.tcx;
        // By value: a vector or a receiver, not one in a box or an `Rc`.
        if let Some(elem) = tcx.vec_elem(ty) {
            tcx.intern(TyKind::Ref(true, ty));
            tcx.option(elem);
            self.t.for_targets.insert(e, ForKind::Vec);
            return elem;
        }
        if let Some((ChanEnd::Receiver, elem)) = tcx.chan_of(ty) {
            tcx.intern(TyKind::Ref(false, ty));
            tcx.option(elem);
            self.t.for_targets.insert(e, ForKind::Recv);
            return elem;
        }
        if tcx.pointee(ty).is_some() {
            let inner = tcx.auto_deref(ty);
            if let Some(elem) = tcx.vec_elem(inner) {
                if self.mut_loop_over_rc(e) {
                    return Ty::ERROR;
                }
                let tcx = &mut self.t.tcx;
                let mutable = tcx.deref_mutability(ty) == Some(true);
                tcx.intern(TyKind::Ref(false, inner));
                self.t.for_targets.insert(e, ForKind::VecRef);
                return self.t.tcx.intern(TyKind::Ref(mutable, elem));
            }
            if let Some((ChanEnd::Receiver, elem)) = tcx.chan_of(inner) {
                tcx.intern(TyKind::Ref(false, inner));
                tcx.option(elem);
                self.t.for_targets.insert(e, ForKind::RecvRef);
                return elem;
            }
        }
        if !self.t.tcx.has_error(ty) {
            self.not_iterable(e, ty);
        }
        Ty::ERROR
    }

    /// E0239 for the target `e`, of type `ty`, which a `for` loop can't
    /// iterate over.
    fn not_iterable(&mut self, e: ExprId, ty: Ty) {
        let span = self.span(e);
        let inner = self.t.tcx.auto_deref(ty);
        // The place as written, without a `&` in front: `s` for `&s`.
        let place = match self.m.expr(e).kind {
            ExprKind::Ref(_, a) => a,
            _ => e,
        };
        let text = self.is_place_form(place).then(|| self.place_text(place));
        let d = if self.t.tcx.vec_elem(inner).is_some() {
            let in_rc = self.around_rc_deref(place).is_some();
            let hint = match &text {
                Some(v) if in_rc => format!("iterate over `&{v}`"),
                Some(v) => format!("iterate over `&{v}` or `&mut {v}`"),
                None => "iterate over a reference to the vector: `&v` or `&mut v`".to_string(),
            };
            let msg = format!("cannot iterate over a `{}` by value", self.ty_name(ty));
            Diagnostic::error("E0239", msg)
                .primary(span, "this would move the vector out of its owner")
                .note("a `for` loop consumes a `Vec` it is given by value, but not one inside a box or an `Rc`")
                .hint(hint)
        } else {
            let msg = format!("`{}` is not iterable", self.ty_name(ty));
            let hint = if inner == Ty::STRING {
                let s = text.unwrap_or_else(|| "s".to_string());
                format!("iterate over its characters with `for c in &{s}.chars()`")
            } else {
                "a `for` loop iterates over an integer range `a..b`, a vector `v`, `&v` or `&mut v`, or a channel's `Receiver`".to_string()
            };
            Diagnostic::error("E0239", msg)
                .primary(span, "a `for` loop can't iterate over this")
                .hint(hint)
        };
        self.err(d);
    }
}
