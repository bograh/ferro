//! Lowering of `select`.
//!
//! The receivers are borrowed in order, and each arm gets a place for what
//! it receives, an `Option[T]` that starts as `None`. `Callee::Select`
//! waits and writes the value of the arm it picks into that arm's place;
//! the others stay `None`. Then the index it gives picks the arm, which
//! matches its pattern against its place like a one-arm `match`.

use ferro_diag::Span;
use ferro_sema::BuiltinEnum;
use ferro_syntax::ast::{ExprId, ExprKind, SelectArm, SelectArmKind};

use super::{FnLowerer, ScopeKind};
use crate::fir::*;

impl FnLowerer<'_> {
    pub(super) fn lower_select(&mut self, dest: &Place, arms: &[SelectArm], span: Span) {
        let mut handles = vec![];
        let mut outs = vec![];
        let mut out_refs = vec![];
        for arm in arms {
            let SelectArmKind::Recv(_, call) = arm.kind else {
                continue;
            };
            let ExprKind::MethodCall(recv, _, _) = self.m.expr(call).kind else {
                unreachable!("sema allows only `rx.recv()` in a select arm")
            };
            let handle = self.tcx.auto_deref(self.t.value_ty(recv));
            let lookup = |this: &Self, ty| this.t.tcx.lookup(&ty).expect("made by sema");
            let handle_ref = lookup(self, TyKind::Ref(false, handle));
            let op = match self.borrowed_receiver(recv, handle_ref) {
                Operand::Copy(place) => Operand::Copy(place),
                op => {
                    let tmp = self.temp(handle_ref);
                    self.assign(&tmp, Rvalue::Use(op), span);
                    Operand::Copy(tmp)
                }
            };
            handles.push(op);
            let opt = self.t.ty(call);
            let out = self.temp(opt);
            let none = Rvalue::Variant(opt, BuiltinEnum::NONE, vec![]);
            self.assign(&out, none, span);
            let out_ref = self.temp(lookup(self, TyKind::Ref(true, opt)));
            self.assign(&out_ref, Rvalue::Ref(true, out.clone()), span);
            outs.push(out);
            out_refs.push(Operand::Copy(out_ref));
        }
        let default = arms
            .iter()
            .find(|a| matches!(a.kind, SelectArmKind::Default));
        let picked = self.temp(Ty::I64);
        let args = handles.into_iter().chain(out_refs).collect();
        let callee = Callee::Select {
            default: default.is_some(),
        };
        self.emit_call(&picked, callee, args, span);
        let join = self.new_block();
        let recv_arms = arms.iter().filter_map(|a| match a.kind {
            SelectArmKind::Recv(pat, _) => Some((pat, a.body)),
            _ => None,
        });
        for (k, ((pat, body), out)) in recv_arms.zip(outs).enumerate() {
            let is_k = self.temp(Ty::BOOL);
            let k = Operand::Const(Const::Int(k as i128), Ty::I64);
            let cond = Rvalue::Binary(BinOp::Eq, Operand::Copy(picked.clone()), k);
            self.assign(&is_k, cond, span);
            let (then_bb, next) = (self.new_block(), self.new_block());
            self.terminate(Terminator::Branch {
                cond: Operand::Copy(is_k),
                then_bb,
                else_bb: next,
            });
            self.switch_to(then_bb);
            self.push_scope(ScopeKind::Vars);
            self.match_and_take(pat, out, None);
            self.arm_body(dest, body, join);
            self.switch_to(next);
        }
        match default {
            Some(arm) => {
                self.push_scope(ScopeKind::Vars);
                self.arm_body(dest, arm.body, join);
            }
            // The runtime gives no other index.
            None => self.terminate(Terminator::Unreachable),
        }
        self.switch_to(join);
    }

    /// The body of an arm, in the scope of its bindings, then on to `join`.
    fn arm_body(&mut self, dest: &Place, body: ExprId, join: BlockId) {
        self.lower_into(dest, body);
        self.pop_scope(self.m.expr(body).span);
        self.goto(join);
    }
}
