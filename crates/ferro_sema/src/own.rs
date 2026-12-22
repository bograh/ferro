//! Ownership rules that need only the AST and its types: where references
//! may appear (E0310). References live only in parameters and in the
//! bindings of `match`, `if let` and `while let`, so no reference outlives
//! the call or match it was made for, and no lifetimes are needed.

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{Builtin, MethodRes, Res, Ty};

/// Where a type is written, for the E0310 checks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypePos {
    Param,
    Return,
    Field,
    Let,
}

const ESCAPE_HINT: &str =
    "references can only be parameters; return and store values, not references to them";

impl Checker<'_> {
    /// Resolves a type written at `pos`. A reference type is allowed only
    /// as the whole type of a parameter; anywhere else it is E0310, and the
    /// type becomes the error type so its uses don't report again.
    pub(crate) fn resolve_type_at(&mut self, t: &TypeExpr, pos: TypePos) -> Ty {
        let ty = self.resolve_type(t);
        let ok = match (&t.kind, pos) {
            (TypeExprKind::Ref(_, inner), TypePos::Param) => {
                self.reject_ref_types(inner, "a reference can't point to another reference")
            }
            (_, TypePos::Param) => self.reject_ref_types(t, ""),
            (_, TypePos::Return) => self.reject_ref_types(t, "a function can't return a reference"),
            (_, TypePos::Field) => self.reject_ref_types(t, "a field can't hold a reference"),
            (_, TypePos::Let) => self.reject_ref_types(t, "a variable can't hold a reference"),
        };
        if ok { ty } else { Ty::ERROR }
    }

    /// Reports E0310 for every outermost reference type in `t`, with
    /// message `what` (references inside tuples get their own message).
    /// Returns true if there were none.
    fn reject_ref_types(&mut self, t: &TypeExpr, what: &str) -> bool {
        match &t.kind {
            TypeExprKind::Ref(..) => {
                self.err(
                    Diagnostic::error("E0310", what.to_string())
                        .primary(t.span, "reference type not allowed here")
                        .hint(ESCAPE_HINT),
                );
                false
            }
            TypeExprKind::Tuple(elems) => {
                let mut ok = true;
                for e in elems {
                    ok &= self.reject_ref_types(e, "a tuple can't hold a reference");
                }
                ok
            }
            TypeExprKind::Named(_) | TypeExprKind::Unit => true,
        }
    }

    /// Reports references that could outlive the call or match they were
    /// made for (E0310): `&`/`&mut` anywhere but a call argument or the
    /// scrutinee of `match`, `if let` or `while let`, and tuples and
    /// `let`/`var` variables that would hold a reference.
    pub(crate) fn check_ref_escapes(&mut self, body: &Block) {
        self.escapes_in_block(body);
    }

    /// Returns true if it reported an error.
    fn escapes_in_block(&mut self, b: &Block) -> bool {
        let mut reported = false;
        for stmt in &b.stmts {
            reported |= match stmt {
                Stmt::Let { pat, init, .. } => {
                    // One error per statement: `let y = &x` is reported at
                    // the `&`, not again at `y`.
                    self.escapes_in(*init, false) || self.ref_bindings(*pat)
                }
                Stmt::Expr(e) => self.escapes_in(*e, false),
            };
        }
        if let Some(tail) = b.tail {
            reported |= self.escapes_in(tail, false);
        }
        reported
    }

    /// Checks `e`; `allowed` says whether `e` may be a `&`/`&mut`
    /// expression. Returns true if it reported an error.
    fn escapes_in(&mut self, e: ExprId, allowed: bool) -> bool {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::Error => false,
            ExprKind::Ref(_, a) => {
                let here = !allowed;
                if here {
                    self.err(
                        Diagnostic::error("E0310", "a reference can't be created here")
                            .primary(span, "only allowed as a call argument or a `match` scrutinee")
                            .hint("pass `&x` or `&mut x` straight to a function or method, or match on it with `match`, `if let` or `while let`"),
                    );
                }
                self.escapes_in(*a, false) || here
            }
            ExprKind::Unary(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _) => self.escapes_in(*a, false),
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) => {
                self.escapes_in(*a, false) | self.escapes_in(*b, false)
            }
            ExprKind::Call(callee, args) => {
                let is_call = !self.t.variant.contains_key(&e)
                    && matches!(
                        self.t.res.get(callee),
                        Some(Res::Fn(_))
                            | Some(Res::Builtin(
                                Builtin::Print | Builtin::Println | Builtin::Eprintln
                            ))
                    );
                self.escapes_in_all(args, is_call)
            }
            ExprKind::MethodCall(recv, _, args) => {
                let is_call = matches!(
                    self.t.method.get(&e),
                    Some(MethodRes::Method(_) | MethodRes::Assoc(_))
                );
                self.escapes_in(*recv, false) | self.escapes_in_all(args, is_call)
            }
            ExprKind::Tuple(elems) => {
                let mut reported = false;
                for &el in elems {
                    if self.escapes_in(el, false) {
                        reported = true;
                    } else if self.t.tcx.contains_ref(self.t.ty(el)) {
                        let msg = format!("this element is a `{}`", self.ty_name(self.t.ty(el)));
                        let span = self.span(el);
                        self.err(
                            Diagnostic::error("E0310", "a tuple can't hold a reference")
                                .primary(span, msg)
                                .hint(ESCAPE_HINT),
                        );
                        reported = true;
                    }
                }
                reported
            }
            ExprKind::StructLit(_, fields) => fields
                .iter()
                .fold(false, |r, f| self.escapes_in(f.value, false) | r),
            ExprKind::If(cond, then, els) => {
                self.escapes_in(*cond, false)
                    | self.escapes_in_block(then)
                    | els.is_some_and(|e| self.escapes_in(e, false))
            }
            ExprKind::IfLet(_, scrut, then, els) => {
                self.escapes_in(*scrut, true)
                    | self.escapes_in_block(then)
                    | els.is_some_and(|e| self.escapes_in(e, false))
            }
            ExprKind::WhileLet(_, scrut, body) => {
                self.escapes_in(*scrut, true) | self.escapes_in_block(body)
            }
            ExprKind::Match(scrut, arms) => {
                let mut reported = self.escapes_in(*scrut, true);
                for arm in arms {
                    if let Some(g) = arm.guard {
                        reported |= self.escapes_in(g, false);
                    }
                    reported |= self.escapes_in(arm.body, false);
                }
                reported
            }
            ExprKind::While(cond, body) => {
                self.escapes_in(*cond, false) | self.escapes_in_block(body)
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.escapes_in_block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                v.is_some_and(|v| self.escapes_in(v, false))
            }
        }
    }

    fn escapes_in_all(&mut self, es: &[ExprId], allowed: bool) -> bool {
        es.iter()
            .fold(false, |r, e| self.escapes_in(*e, allowed) | r)
    }

    /// E0310 for each variable bound by the `let` pattern `p` whose type
    /// holds a reference. Returns true if it reported an error.
    fn ref_bindings(&mut self, p: PatId) -> bool {
        let subs: Vec<PatId> = match &self.m.pat(p).kind {
            PatKind::Binding(name) => {
                let name = *name;
                let Some(&local) = self.t.pat_local.get(&p) else {
                    return false;
                };
                let ty = self.t.local(local).ty;
                if !self.t.tcx.contains_ref(ty) {
                    return false;
                }
                let label = format!(
                    "`{}` would have type `{}`",
                    self.name(name.sym),
                    self.ty_name(ty)
                );
                self.err(
                    Diagnostic::error("E0310", "a variable can't hold a reference")
                        .primary(name.span, label)
                        .hint("use the reference where it is, or bind it in a `match` arm"),
                );
                return true;
            }
            PatKind::Tuple(elems) => elems.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
            // The alternatives bind the same variables.
            PatKind::Or(alts) => alts[..1].to_vec(),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
        };
        subs.into_iter()
            .fold(false, |r, s| self.ref_bindings(s) | r)
    }
}
