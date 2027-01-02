//! Lowering of `?` and of the methods of `Option` and `Result`.
//!
//! Each is a test of the value's discriminant, like a `match` on it. A
//! value that is taken apart is first moved into a temporary of its own;
//! what its variant holds is then read bitwise and the temporary is
//! consumed, as for the scrutinee of a moving `match` arm. A value that
//! isn't returned is dropped explicitly, so drop elaboration sees it gone.

use ferro_diag::Span;
use ferro_sema::BuiltinEnum;
use ferro_syntax::ast::{ExprId, ExprKind};

use super::panic::panic_call;
use super::{FnLowerer, return_place};
use crate::fir::*;

impl<'a> FnLowerer<'a> {
    /// The value of `e`, which is in a consuming position, moved into a
    /// new temporary.
    pub(super) fn owned_temp(&mut self, e: ExprId) -> Place {
        if !self.is_place_expr(e) {
            return self.temp_of(e);
        }
        let ty = self.t.ty(e);
        let place = self.place_of(e);
        let tmp = self.temp(ty);
        let value = self.read(place, ty);
        self.assign(&tmp, Rvalue::Use(value), self.m.expr(e).span);
        tmp
    }

    /// Whether the enum at `place` holds variant `vi`, as a `bool`.
    fn holds_variant(&mut self, place: Place, vi: u32, span: Span) -> Rvalue {
        let disc = self.temp(Ty::U32);
        self.assign(&disc, Rvalue::Discriminant(place), span);
        let expected = Operand::Const(Const::Int(vi as i128), Ty::U32);
        Rvalue::Binary(BinOp::Eq, Operand::Copy(disc), expected)
    }

    /// Ends the current block with a branch to `then_bb` if the enum at
    /// `place` holds variant `vi`, and to `else_bb` otherwise.
    pub(super) fn branch_on_variant(
        &mut self,
        place: Place,
        vi: u32,
        then_bb: BlockId,
        else_bb: BlockId,
        span: Span,
    ) {
        let test = self.holds_variant(place, vi, span);
        let cond = self.temp(Ty::BOOL);
        self.assign(&cond, test, span);
        self.terminate(Terminator::Branch {
            cond: Operand::Copy(cond),
            then_bb,
            else_bb,
        });
    }

    /// Moves what variant `vi` of the temporary `tmp` holds into `dest`,
    /// using `tmp` up.
    pub(super) fn take_payload(&mut self, dest: &Place, tmp: &Place, vi: u32, span: Span) {
        let value = Operand::Copy(payload(tmp, vi));
        self.assign(dest, Rvalue::Use(value), span);
        self.push(StatementKind::Consume(tmp.clone()), span);
    }

    /// Drops the whole local `place` if its type needs dropping.
    fn drop_if_needed(&mut self, place: &Place, span: Span) {
        if self
            .t
            .tcx
            .needs_drop(self.locals[place.local.0 as usize].ty)
        {
            self.drop_place(place.clone(), span);
        }
    }

    /// `a?`: on `Ok` or `Some`, what it holds; on `Err` or `None`, an early
    /// return of `Err` with the same error, or of `None`. The return drops
    /// every live local, as `return` does.
    pub(super) fn lower_try(&mut self, dest: &Place, a: ExprId, span: Span) {
        let Some(which) = self.tcx.builtin_enum_of(self.t.value_ty(a)) else {
            // `(return x)?`: there is nothing to test.
            self.temp_of(a);
            return;
        };
        let tmp = self.owned_temp(a);
        let ok_bb = self.new_block();
        let fail_bb = self.new_block();
        self.branch_on_variant(tmp.clone(), which.success(), ok_bb, fail_bb, span);
        self.switch_to(fail_bb);
        let ret_ty = self.locals[0].ty;
        let fields = match which {
            BuiltinEnum::Option => vec![],
            BuiltinEnum::Result => vec![Operand::Copy(payload(&tmp, BuiltinEnum::ERR))],
        };
        let failure = Rvalue::Variant(ret_ty, which.failure(), fields);
        self.assign(&return_place(), failure, span);
        self.push(StatementKind::Consume(tmp.clone()), span);
        self.drop_scopes_from(0, span);
        self.terminate(Terminator::Return);
        self.switch_to(ok_bb);
        self.take_payload(dest, &tmp, which.success(), span);
    }

    /// `recv.is_some()` and friends: compares the discriminant of the
    /// receiver, borrowed where it is, with variant `vi`.
    pub(super) fn lower_is_variant(&mut self, dest: &Place, recv: ExprId, vi: u32, span: Span) {
        let place = self.deref_place_of(recv);
        let test = self.holds_variant(place, vi, span);
        self.assign(dest, test, span);
    }

    /// `recv.unwrap()` (the call `call`): what the `Some` or `Ok` holds, or
    /// a panic located at the method name, as in Rust. For an `Err`, it shows
    /// the error with `{:?}`, which every type has.
    pub(super) fn lower_unwrap(&mut self, dest: &Place, call: ExprId, recv: ExprId) {
        let ExprKind::MethodCall(_, name, _) = &self.m.expr(call).kind else {
            unreachable!("`unwrap` is a method call");
        };
        let span = name.span;
        let which = self
            .t
            .tcx
            .builtin_enum_of(self.t.value_ty(recv))
            .expect("`unwrap` checked by sema");
        let tmp = self.owned_temp(recv);
        let ok_bb = self.new_block();
        let fail_bb = self.new_block();
        self.branch_on_variant(tmp.clone(), which.success(), ok_bb, fail_bb, span);
        self.switch_to(fail_bb);
        let lit = |text: &str| FmtPiece::Lit(text.to_string());
        let (pieces, args) = match which {
            BuiltinEnum::Option => (vec![lit("called `unwrap()` on a `None` value")], vec![]),
            BuiltinEnum::Result => (
                vec![
                    lit("called `unwrap()` on an `Err` value: "),
                    FmtPiece::Arg { debug: true },
                ],
                vec![Operand::Copy(payload(&tmp, BuiltinEnum::ERR))],
            ),
        };
        self.terminate(panic_call(dest, PanicMessage::Format(pieces), args, span));
        self.switch_to(ok_bb);
        self.take_payload(dest, &tmp, which.success(), span);
    }

    /// `recv.unwrap_or(default)`: the receiver is moved first, then the
    /// default; whichever isn't the result is dropped.
    pub(super) fn lower_unwrap_or(
        &mut self,
        dest: &Place,
        recv: ExprId,
        default: ExprId,
        span: Span,
    ) {
        let ty = self.t.value_ty(recv);
        let which = self
            .t
            .tcx
            .builtin_enum_of(ty)
            .expect("`unwrap_or` checked by sema");
        let value_ty = self
            .t
            .tcx
            .builtin_payload(ty, which.success())
            .expect("`Some` and `Ok` hold a value");
        let tmp = self.owned_temp(recv);
        let fallback = self.temp(value_ty);
        self.lower_into(&fallback, default);
        let ok_bb = self.new_block();
        let fail_bb = self.new_block();
        let join = self.new_block();
        self.branch_on_variant(tmp.clone(), which.success(), ok_bb, fail_bb, span);
        self.switch_to(ok_bb);
        self.take_payload(dest, &tmp, which.success(), span);
        self.drop_if_needed(&fallback, span);
        self.goto(join);
        self.switch_to(fail_bb);
        // Nothing for `None`; the error for `Err`.
        self.drop_if_needed(&tmp, span);
        let value = self.read(fallback, value_ty);
        self.assign(dest, Rvalue::Use(value), span);
        self.goto(join);
        self.switch_to(join);
    }

    /// `recv.ok()` or `recv.err()` (the call `call`): `Some` of what
    /// variant `vi` of the receiver holds, or `None`, dropping what the
    /// other variant holds.
    pub(super) fn lower_variant_to_option(
        &mut self,
        dest: &Place,
        call: ExprId,
        recv: ExprId,
        vi: u32,
    ) {
        let span = self.m.expr(call).span;
        let option = self.t.ty(call);
        let tmp = self.owned_temp(recv);
        let some_bb = self.new_block();
        let none_bb = self.new_block();
        let join = self.new_block();
        self.branch_on_variant(tmp.clone(), vi, some_bb, none_bb, span);
        self.switch_to(some_bb);
        let value = Operand::Copy(payload(&tmp, vi));
        self.assign(
            dest,
            Rvalue::Variant(option, BuiltinEnum::SOME, vec![value]),
            span,
        );
        self.push(StatementKind::Consume(tmp.clone()), span);
        self.goto(join);
        self.switch_to(none_bb);
        self.drop_if_needed(&tmp, span);
        self.assign(
            dest,
            Rvalue::Variant(option, BuiltinEnum::NONE, vec![]),
            span,
        );
        self.goto(join);
        self.switch_to(join);
    }

    /// `recv.map(f)` and the other methods `m` with a function (the call
    /// `call`). The receiver is moved first, then the function. One variant
    /// makes the call, with what it holds; the other one passes on what it
    /// holds, and the function is dropped without a call.
    pub(super) fn lower_enum_fn(
        &mut self,
        dest: &Place,
        m: EnumFn,
        call: ExprId,
        recv: ExprId,
        f: ExprId,
    ) {
        let span = self.m.expr(call).span;
        let (ty, ret) = (self.t.value_ty(recv), self.t.ty(call));
        let which = self
            .t
            .tcx
            .builtin_enum_of(ty)
            .expect("the method is checked by sema");
        let tmp = self.owned_temp(recv);
        if self.t.value_ty(f) == Ty::NEVER {
            // `o.map(return 3)`: nothing to call.
            self.temp_of(f);
            return;
        }
        let f = self.called_once(f);
        let called = m.called_on(which);
        let other = match called == which.success() {
            true => which.failure(),
            false => which.success(),
        };
        let call_bb = self.new_block();
        let other_bb = self.new_block();
        let join = self.new_block();
        self.branch_on_variant(tmp.clone(), called, call_bb, other_bb, span);

        self.switch_to(call_bb);
        let payload_ty = |this: &Self, ty, vi| this.t.tcx.builtin_payload(ty, vi);
        let args = match payload_ty(self, ty, called) {
            Some(held_ty) => {
                let held = self.temp(held_ty);
                self.take_payload(&held, &tmp, called, span);
                vec![self.read(held, held_ty)]
            }
            None => {
                self.push(StatementKind::Consume(tmp.clone()), span);
                vec![]
            }
        };
        match m {
            EnumFn::Map | EnumFn::MapErr => {
                let made_ty = payload_ty(self, ret, called).expect("holds the result");
                let made = self.temp(made_ty);
                self.call_once(&made, f, args, span);
                let made = self.read(made, made_ty);
                self.assign(dest, Rvalue::Variant(ret, called, vec![made]), span);
            }
            EnumFn::AndThen | EnumFn::UnwrapOrElse => self.call_once(dest, f, args, span),
        }
        self.goto(join);

        self.switch_to(other_bb);
        match m {
            EnumFn::UnwrapOrElse => self.take_payload(dest, &tmp, other, span),
            EnumFn::Map | EnumFn::MapErr | EnumFn::AndThen => {
                let held = payload_ty(self, ty, other).map(|_| Operand::Copy(payload(&tmp, other)));
                let held = held.into_iter().collect();
                self.assign(dest, Rvalue::Variant(ret, other, held), span);
                self.push(StatementKind::Consume(tmp), span);
            }
        }
        self.goto(join);
        self.switch_to(join);
    }
}

/// The single field of variant `vi` of the enum at `place`.
fn payload(place: &Place, vi: u32) -> Place {
    place.project(Proj::VariantField {
        variant: vi,
        field: 0,
    })
}
