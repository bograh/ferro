//! Channels: `chan[T](capacity)`, and the methods of `Sender[T]` and
//! `Receiver[T]`.
//!
//! `chan` is a built-in function like `format`, and `Sender` and
//! `Receiver` are built-in types like `Rc`: a function or a type of the
//! program with that name wins. Both methods borrow the handle, through
//! any references and boxes, like a method with `&self`. `send` moves its
//! argument in. A clone is another handle (`MethodRes::Clone`).

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{Builtin, ChanEnd, ChanMethod, MethodRes, Res, Ty, TyKind};

/// What `chan` does, for hints.
const CHAN_HINT: &str = "say what the channel holds, e.g. `chan[int](10)`";

impl Checker<'_> {
    /// `chan(args)`, or `chan[items](args)` with type arguments. The type
    /// of the values is the type argument, or else the one that the
    /// expected type says: `let (tx, rx): (Sender[u8], Receiver[u8]) =
    /// chan(1)`.
    pub(crate) fn chan_call(
        &mut self,
        call: ExprId,
        callee: ExprId,
        items: Option<&[ExprId]>,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        self.t.res.insert(callee, Res::Builtin(Builtin::Chan));
        if items.is_some() {
            self.type_name_expr(callee);
        }
        let elem = match items {
            Some([item]) => self.type_arg(*item),
            Some(items) => {
                for &i in items {
                    self.type_arg(i);
                }
                let msg = format!(
                    "function `chan` takes 1 type argument but {} were supplied",
                    items.len()
                );
                let d = Diagnostic::error("E0236", msg)
                    .primary(self.span(callee), "expected 1 type argument")
                    .hint(CHAN_HINT);
                self.err(d);
                Ty::ERROR
            }
            None => match expected.and_then(|t| self.expected_elem(t)) {
                Some(elem) => elem,
                None => {
                    if expected != Some(Ty::ERROR) {
                        let d = Diagnostic::error("E0237", "type annotations needed")
                            .primary(self.span(callee), "can't tell what this channel holds")
                            .hint(CHAN_HINT);
                        self.err(d);
                    }
                    Ty::ERROR
                }
            },
        };
        self.check_call_args(call, "function `chan`", &[Ty::I64], args);
        if elem == Ty::ERROR || self.needs_size(elem, self.span(callee), "`chan`") {
            return Ty::ERROR;
        }
        let tx = self.t.tcx.intern(TyKind::Chan(ChanEnd::Sender, elem));
        let rx = self.t.tcx.intern(TyKind::Chan(ChanEnd::Receiver, elem));
        self.t.tcx.intern(TyKind::Tuple(vec![tx, rx]))
    }

    /// The type of the values of the channel that the expected type
    /// `(Sender[T], Receiver[T])` is made of.
    fn expected_elem(&self, expected: Ty) -> Option<Ty> {
        let TyKind::Tuple(elems) = self.t.tcx.kind(expected) else {
            return None;
        };
        let [tx, rx] = elems[..] else {
            return None;
        };
        match (self.t.tcx.chan_of(tx), self.t.tcx.chan_of(rx)) {
            (Some((ChanEnd::Sender, t)), _) | (_, Some((ChanEnd::Receiver, t))) => Some(t),
            _ => None,
        }
    }

    /// `recv.name(args)` where the receiver, through any references and
    /// boxes, is the handle `self_ty`.
    pub(crate) fn chan_method(
        &mut self,
        e: ExprId,
        self_ty: Ty,
        name: Ident,
        args: &[ExprId],
    ) -> Ty {
        let (end, elem) = self.t.tcx.chan_of(self_ty).expect("a channel");
        let method = self.name(name.sym).to_string();
        let Some(m) = ChanMethod::named(end, &method) else {
            self.check_args_only(args);
            let msg = format!(
                "no method named `{method}` found for type `{}`",
                self.ty_name(self_ty)
            );
            let has = match end {
                ChanEnd::Sender => "a `Sender` has `send(value)` and `clone()`",
                ChanEnd::Receiver => "a `Receiver` has `recv()` and `clone()`",
            };
            let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
            self.err(d.hint(has));
            return Ty::ERROR;
        };
        // For lowering, which borrows the receiver as this.
        self.t.tcx.intern(TyKind::Ref(false, self_ty));
        // Recorded first, so that `&` in the arguments counts as a call
        // argument (E0310).
        self.t.method.insert(e, MethodRes::Chan(m));
        let what = format!("method `{method}`");
        let ret = match m {
            ChanMethod::Send => {
                self.check_call_args(e, &what, &[elem], args);
                self.t.tcx.result(Ty::UNIT, elem)
            }
            ChanMethod::Recv => {
                self.check_call_args(e, &what, &[], args);
                self.t.tcx.option(elem)
            }
        };
        ret
    }
}
