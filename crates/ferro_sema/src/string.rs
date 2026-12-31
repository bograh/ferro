//! `String`: the associated function `String.new()` and the methods of
//! strings.
//!
//! Literals, `==`, `!=` and `+` are checked with the other expressions.
//! Every method borrows its receiver, through any references and boxes,
//! like a user method with `&self` or `&mut self`, so the ownership and
//! aliasing rules apply to it unchanged.

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{MethodRes, StringMethod, Ty, TyKind};

/// The methods of `String`, for hints.
const STRING_METHODS: &str = "`len`, `is_empty`, `push`, `push_str`, `trim`, `to_upper`, `to_lower`, `chars`, `split_whitespace`, `substring`, `find`, `find_from`, `find_whitespace_from`, `is_char_boundary`, `parse_int`, `parse_float` and `clone`";

impl Checker<'_> {
    /// `String.name(args)`. Only `String.new()` exists.
    pub(crate) fn string_assoc_call(&mut self, e: ExprId, name: Ident, args: &[ExprId]) -> Ty {
        let method = self.name(name.sym).to_string();
        if method != "new" {
            self.check_args_only(args);
            let msg = format!("no associated function named `{method}` found for type `String`");
            self.err(
                Diagnostic::error("E0225", msg)
                    .primary(name.span, "not found")
                    .hint("`String` has `String.new()`, which makes an empty string; a string literal like `\"hi\"` is a `String` too"),
            );
            return Ty::ERROR;
        }
        self.check_call_args(e, "function `String.new`", &[], args);
        self.t.method.insert(e, MethodRes::StringNew);
        Ty::STRING
    }

    /// `recv.name(args)` on a `String`, reached through any references and
    /// boxes.
    pub(crate) fn string_method(
        &mut self,
        e: ExprId,
        recv: ExprId,
        name: Ident,
        args: &[ExprId],
    ) -> Ty {
        let method = self.name(name.sym).to_string();
        let Some(m) = StringMethod::named(&method) else {
            self.check_args_only(args);
            let msg = format!("no method named `{method}` found for type `String`");
            let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
            let names = StringMethod::ALL.map(|m| m.name());
            let d = self.similar_name_hint(d, name.sym, names.into_iter().chain(["clone"]));
            self.err(d.hint(format!("a `String` has {STRING_METHODS}")));
            return Ty::ERROR;
        };
        if m.receiver() == ReceiverKind::RefMut {
            self.check_mut_borrow(recv, Some(Ty::STRING));
        }
        let (params, ret) = self.string_sig(m);
        self.check_call_args(e, &format!("method `{method}`"), &params, args);
        self.t.method.insert(e, MethodRes::String(m));
        ret
    }

    /// The parameter types of method `m` after the receiver, and its
    /// return type. The receiver's reference type is made too, for
    /// lowering to find.
    pub(crate) fn string_sig(&mut self, m: StringMethod) -> (Vec<Ty>, Ty) {
        let tcx = &mut self.t.tcx;
        tcx.intern(TyKind::Ref(
            m.receiver() == ReceiverKind::RefMut,
            Ty::STRING,
        ));
        match m {
            StringMethod::Len => (vec![], Ty::I64),
            StringMethod::IsEmpty => (vec![], Ty::BOOL),
            StringMethod::Push => (vec![Ty::CHAR], Ty::UNIT),
            StringMethod::PushStr => (vec![tcx.intern(TyKind::Ref(false, Ty::STRING))], Ty::UNIT),
            StringMethod::Trim | StringMethod::ToUpper | StringMethod::ToLower => {
                (vec![], Ty::STRING)
            }
            StringMethod::ParseInt => (vec![], tcx.result(Ty::I64, Ty::STRING)),
            StringMethod::ParseFloat => (vec![], tcx.result(Ty::F64, Ty::STRING)),
            StringMethod::Chars => (vec![], tcx.intern(TyKind::Vec(Ty::CHAR))),
            StringMethod::SplitWhitespace => (vec![], tcx.intern(TyKind::Vec(Ty::STRING))),
            StringMethod::Substring => (vec![Ty::I64, Ty::I64], Ty::STRING),
            StringMethod::Find => {
                let pat = tcx.intern(TyKind::Ref(false, Ty::STRING));
                (vec![pat], tcx.option(Ty::I64))
            }
            StringMethod::FindFrom => {
                let pat = tcx.intern(TyKind::Ref(false, Ty::STRING));
                (vec![pat, Ty::I64], tcx.option(Ty::I64))
            }
            StringMethod::FindWhitespaceFrom => (vec![Ty::I64], tcx.option(Ty::I64)),
            StringMethod::IsCharBoundary => (vec![Ty::I64], Ty::BOOL),
        }
    }
}
