//! Type parameters and type arguments: declaring parameters and their
//! bounds, `impl` headers, type arguments written in expressions
//! (`f[int](x)`), and what a type argument may be.
//!
//! What the type arguments of a call are when they aren't written is
//! worked out in `infer`.

use std::collections::HashSet;

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, is_builtin_type_name, is_reserved_type_name};
use crate::own::TypePos;
use crate::{Bound, ParamDef, ParamId, TemplateId, Ty, TyKind};

/// The bounds a program can write, by name.
const BOUNDS: [(&str, Bound); 4] = [
    ("Copy", Bound::Copy),
    ("Clone", Bound::Clone),
    ("Eq", Bound::Eq),
    ("Ord", Bound::Ord),
];

pub(crate) fn bound_name(b: Bound) -> &'static str {
    match b {
        Bound::Copy => "Copy",
        Bound::Clone => "Clone",
        Bound::Eq => "Eq",
        Bound::Ord => "Ord",
    }
}

/// The name of the type that the `impl` block `imp` is for, and the type
/// arguments after it.
pub(crate) fn impl_type(imp: &ImplDecl) -> (Ident, &[TypeExpr]) {
    match &imp.ty.kind {
        TypeExprKind::Named(sym) => {
            let span = imp.ty.span;
            (Ident { sym: *sym, span }, &[])
        }
        TypeExprKind::Generic(name, args) => (*name, args),
        TypeExprKind::Unit | TypeExprKind::Tuple(_) | TypeExprKind::Ref(..) => {
            unreachable!("the parser only allows named types")
        }
    }
}

/// What the name of a user-defined type stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TypeRef {
    /// A type: `Point`, `Self`, `Stack[int]`.
    Ty(Ty),
    /// A generic type without its arguments: `Stack`.
    Template(TemplateId),
}

/// Why a type can't be a type argument. See `Checker::arg_fault`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgFault {
    /// It is or contains a reference (E0310).
    Ref,
    /// It is or contains `!` (E0236).
    Never,
    /// It is or contains the error type: reported already.
    Error,
}

impl Checker<'_> {
    // ----- names ---------------------------------------------------------

    /// The type parameter called `sym` that is in scope.
    pub(crate) fn type_param(&self, sym: Symbol) -> Option<Ty> {
        let found = self.type_params.iter().rev().find(|(s, _)| *s == sym);
        found.map(|(_, ty)| *ty)
    }

    /// The declaration that the struct or enum `ty` comes from: its
    /// template for an instance, the type itself otherwise. Methods are
    /// found by it.
    pub(crate) fn decl_of(&self, ty: Ty) -> Option<TypeRef> {
        let (_, def) = self.t.tcx.adt_of(ty)?;
        Some(match &def.generic {
            Some((t, _)) => TypeRef::Template(*t),
            None => TypeRef::Ty(ty),
        })
    }

    /// The method or associated function `sym` of the type `ty`.
    pub(crate) fn method_of(&self, ty: Ty, sym: Symbol) -> Option<crate::FnId> {
        let decl = self.decl_of(ty)?;
        self.methods.get(&(decl, sym)).copied()
    }

    /// Whether `sym` is only missing from the methods of `ty` because of an
    /// error in the header of an `impl` block. Not finding it isn't another
    /// error.
    pub(crate) fn is_lost_method(&self, ty: Ty, sym: Symbol) -> bool {
        let decl = self.decl_of(ty);
        decl.is_some_and(|d| {
            self.lost_methods.contains(&(d, sym)) && !self.methods.contains_key(&(d, sym))
        })
    }

    /// `decl` as a type. A template is applied to its own parameters, so
    /// its fields are typed by them.
    pub(crate) fn decl_ty(&mut self, decl: TypeRef) -> Ty {
        match decl {
            TypeRef::Ty(ty) => ty,
            TypeRef::Template(t) => self.t.tcx.template_ty(t),
        }
    }

    /// `decl` as written in messages: `Stack[int]`, or `Stack` without
    /// arguments.
    pub(crate) fn decl_name(&self, decl: TypeRef) -> String {
        match decl {
            TypeRef::Ty(ty) => self.ty_name(ty),
            TypeRef::Template(t) => self.t.tcx.template(t).name.clone(),
        }
    }

    // ----- declarations --------------------------------------------------

    /// Declares the type parameters of an item and brings them into scope,
    /// inside those that are in scope already (the `impl` block's). E0212
    /// for a name that is taken, E0204 for an unknown bound.
    pub(crate) fn declare_type_params(&mut self, generics: &[GenericParam]) -> Vec<ParamId> {
        let mut params = vec![];
        for g in generics {
            let mut bounds = vec![];
            for b in &g.bounds {
                let name = self.name(b.sym);
                match BOUNDS.iter().find(|(n, _)| *n == name) {
                    Some(&(_, bound)) if !bounds.contains(&bound) => bounds.push(bound),
                    Some(_) => {}
                    None => {
                        let msg = format!("cannot find bound `{name}` in this scope");
                        let d = Diagnostic::error("E0204", msg)
                            .primary(b.span, "not found")
                            .hint("a bound is one of `Copy`, `Clone`, `Eq` and `Ord`");
                        self.err(d);
                    }
                }
            }
            let taken = self.param_name_taken(g.name);
            let id = self.t.tcx.add_param(ParamDef {
                name: self.name(g.name.sym).to_string(),
                span: g.name.span,
                bounds,
            });
            if taken {
                self.bad_params.insert(id);
            } else {
                let ty = self.t.tcx.param_ty(id);
                self.type_params.push((g.name.sym, ty));
            }
            params.push(id);
        }
        params
    }

    /// Reports E0212 and returns true if `name` can't be the name of a new
    /// type parameter: it is a type's or another parameter's.
    fn param_name_taken(&mut self, name: Ident) -> bool {
        let text = self.name(name.sym).to_string();
        let d = if is_reserved_type_name(&text) {
            Diagnostic::error("E0212", format!("the name `{text}` is a built-in type"))
                .primary(name.span, "can't be used as a type parameter")
        } else if let Some(&span) = self.type_spans.get(&name.sym) {
            let msg = format!("the name `{text}` is taken by a type");
            Diagnostic::error("E0212", msg)
                .primary(name.span, "can't be used as a type parameter")
                .secondary(span, "the type is defined here")
        } else if let Some(prev) = self.type_param(name.sym)
            && let TyKind::Param(p) = *self.t.tcx.kind(prev)
        {
            let msg = format!("the type parameter `{text}` is declared more than once");
            Diagnostic::error("E0212", msg)
                .primary(name.span, "declared again here")
                .secondary(self.t.tcx.param(p).span, "first declared here")
        } else {
            return false;
        };
        self.err(d.hint("choose another name for this type parameter"));
        true
    }

    /// The type that the `impl` block `imp`, with the type parameters
    /// `params`, is for. The header of a generic type names the type's
    /// parameters, each once and in order (E0243), so that a method belongs
    /// to every instance.
    pub(crate) fn impl_owner(&mut self, imp: &ImplDecl, params: &[ParamId]) -> Ty {
        let (name, args) = impl_type(imp);
        let text = self.name(name.sym).to_string();
        let bad_params = params.iter().any(|p| self.bad_params.contains(p));
        if self.type_param(name.sym).is_some() {
            let msg = format!("an `impl` block is for a type, and `{text}` is a type parameter");
            self.err(Diagnostic::error("E0243", msg).primary(imp.ty.span, "not a type"));
            return Ty::ERROR;
        }
        let template = match self.type_by_name.get(&name.sym) {
            Some(&TypeRef::Ty(ty)) => {
                if args.is_empty() && params.is_empty() {
                    return ty;
                }
                if !bad_params {
                    let msg = format!("the type `{text}` has no type parameters");
                    self.err(
                        Diagnostic::error("E0243", msg)
                            .primary(imp.ty.span, "not a generic type")
                            .hint(format!("write `impl {text}`")),
                    );
                }
                return Ty::ERROR;
            }
            Some(&TypeRef::Template(t)) => t,
            None => {
                let (code, msg) = if is_builtin_type_name(&text) {
                    (
                        "E0230",
                        format!("cannot define methods for the built-in type `{text}`"),
                    )
                } else {
                    ("E0204", format!("cannot find type `{text}` in this scope"))
                };
                let d = Diagnostic::error(code, msg).primary(imp.ty.span, "");
                self.err(self.similar_name_hint(d, name.sym, self.type_names()));
                return Ty::ERROR;
            }
        };
        let own = self.t.tcx.template(template).params.clone();
        let exact = args.len() == own.len()
            && params.len() == own.len()
            && args
                .iter()
                .zip(&imp.generics)
                .all(|(a, g)| matches!(a.kind, TypeExprKind::Named(sym) if sym == g.name.sym));
        if exact && !bad_params {
            let args: Vec<Ty> = params.iter().map(|&p| self.t.tcx.param_ty(p)).collect();
            if self.template_bounds_hold(template, &args, imp.ty.span) {
                return self.t.tcx.instance(template, args);
            }
            return Ty::ERROR;
        }
        let names: Vec<String> = own
            .iter()
            .map(|&p| self.t.tcx.param(p).name.clone())
            .collect();
        if !bad_params {
            let list = names.join(", ");
            let msg = format!(
                "an `impl` block for `{text}` must name its type parameters, each once and in order"
            );
            self.err(
                Diagnostic::error("E0243", msg)
                    .primary(
                        imp.ty.span,
                        format!("expected `{text}[{list}]`, with the parameters of the `impl`"),
                    )
                    .hint(format!("write `impl[{list}] {text}[{list}]`")),
            );
        }
        // The methods use these names; they aren't errors of their own.
        for name in names {
            let sym = self.interner.find(&name).expect("a declared name");
            if self.type_param(sym).is_none() {
                self.type_params.push((sym, Ty::ERROR));
            }
        }
        Ty::ERROR
    }

    // ----- bounds --------------------------------------------------------

    /// Checks the bounds of the type `template` applied to `args`, written
    /// or made at `span` (E0241). Arguments that are errors by themselves
    /// are left to the check that reports those.
    pub(crate) fn template_bounds_hold(
        &mut self,
        template: TemplateId,
        args: &[Ty],
        span: Span,
    ) -> bool {
        let def = self.t.tcx.template(template);
        let what = format!("type `{}`", def.name);
        let params = def.params.clone();
        self.bounds_hold(&params, args, span, |_| what.clone())
    }

    /// Checks that each of `args` satisfies the bounds of its parameter in
    /// `params` (E0241 at `span`, one for each argument). `needed_by` says
    /// what declares the parameter with that index.
    pub(crate) fn bounds_hold(
        &mut self,
        params: &[ParamId],
        args: &[Ty],
        span: Span,
        needed_by: impl Fn(usize) -> String,
    ) -> bool {
        let mut ok = true;
        for (i, (&p, &ty)) in params.iter().zip(args).enumerate() {
            if self.arg_fault(ty).is_some() {
                continue;
            }
            let def = self.t.tcx.param(p);
            let bounds = def.bounds.iter();
            let Some(&b) = bounds.into_iter().find(|b| !self.t.tcx.satisfies(ty, **b)) else {
                continue;
            };
            ok = false;
            let (param, param_span, bound) = (def.name.clone(), def.span, bound_name(b));
            let name = self.ty_name(ty);
            let d = Diagnostic::error("E0241", format!("`{name}` doesn't implement `{bound}`"))
                .primary(span, format!("`{param}` is `{name}` here"))
                .secondary(param_span, format!("`{param}` must implement `{bound}`"))
                .note(format!(
                    "required by the bound `{param}: {bound}` of {}",
                    needed_by(i)
                ));
            let d = self.with_bound_hint(d, ty, b);
            self.err(d);
        }
        ok
    }

    /// `d` with the hint to add the bound `b` to a type parameter, if that
    /// makes `ty` satisfy it.
    pub(crate) fn with_bound_hint(&self, d: Diagnostic, ty: Ty, b: Bound) -> Diagnostic {
        match self.param_without(ty, b) {
            Some(p) => {
                let name = &self.t.tcx.param(p).name;
                d.hint(format!("add a bound: `{name}: {}`", bound_name(b)))
            }
            None => d,
        }
    }

    /// The first type parameter in `ty` that needs the bound `b` for `ty`
    /// to satisfy it. Only for hints: `None` if a bound wouldn't help.
    fn param_without(&self, ty: Ty, b: Bound) -> Option<ParamId> {
        let tcx = &self.t.tcx;
        if tcx.satisfies(ty, b) {
            return None;
        }
        match (tcx.kind(ty), b) {
            (TyKind::Param(p), _) => Some(*p),
            (TyKind::Tuple(elems), Bound::Copy) => {
                let bad = elems.iter().filter(|t| !tcx.satisfies(**t, b));
                let found: Option<Vec<ParamId>> = bad.map(|t| self.param_without(*t, b)).collect();
                found?.first().copied()
            }
            (_, Bound::Clone) => tcx
                .clone_params(ty)
                .into_iter()
                .find_map(|t| match tcx.kind(t) {
                    TyKind::Param(p) if !tcx.satisfies(t, b) => Some(*p),
                    _ => None,
                }),
            _ => None,
        }
    }

    // ----- type arguments ------------------------------------------------

    /// Why `ty` can't be a type argument, if it can't. This is the one
    /// place that decides it, for written and inferred arguments alike:
    /// code that moves, stores and returns a `T` relies on no `T` being a
    /// borrow.
    pub(crate) fn arg_fault(&self, ty: Ty) -> Option<ArgFault> {
        let mut seen = HashSet::new();
        let mut todo = vec![ty];
        let mut fault = None;
        while let Some(ty) = todo.pop() {
            if !seen.insert(ty) {
                continue;
            }
            let kind = self.t.tcx.kind(ty);
            match kind {
                TyKind::Error => return Some(ArgFault::Error),
                TyKind::Ref(..) => fault = Some(ArgFault::Ref),
                TyKind::Never => fault = fault.or(Some(ArgFault::Never)),
                TyKind::Int(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::Unit
                | TyKind::String => {}
                // Its own type arguments were checked by this rule.
                TyKind::Param(_) => {}
                // Fields can't hold references (E0310), so only the type
                // arguments of a struct or enum matter.
                TyKind::Tuple(_)
                | TyKind::Adt(_)
                | TyKind::Box(_)
                | TyKind::Vec(_)
                | TyKind::Rc(_) => {}
            }
            todo.extend(self.t.tcx.parts(kind));
        }
        fault
    }

    /// The name and the type arguments of `Name[..]`, if `e` has that form
    /// and `Name` isn't a variable: `v[i]` is an element.
    pub(crate) fn bracketed(&self, e: ExprId) -> Option<(Ident, Vec<ExprId>)> {
        let (base, items) = match &self.m.expr(e).kind {
            ExprKind::Index(base, item) => (*base, vec![*item]),
            ExprKind::TypeArgs(base, items) => (*base, items.clone()),
            _ => return None,
        };
        let ExprKind::Name(sym) = self.m.expr(base).kind else {
            return None;
        };
        let span = self.span(base);
        (!self.is_local(sym)).then_some((Ident { sym, span }, items))
    }

    pub(crate) fn is_local(&self, sym: Symbol) -> bool {
        self.scopes.iter().any(|s| s.contains_key(&sym))
    }

    /// Whether `sym` names a type of any kind.
    fn names_type(&self, sym: Symbol) -> bool {
        let text = self.name(sym);
        text == "Self"
            || is_builtin_type_name(text)
            || self.type_param(sym).is_some()
            || self.type_by_name.contains_key(&sym)
    }

    /// Whether `e` can only be meant as a type: `int`, `&T`, `Vec[int]`,
    /// but not `x` or `1`. For messages about `f[..]` where `f` isn't
    /// found.
    pub(crate) fn looks_like_type(&self, e: ExprId) -> bool {
        match &self.m.expr(e).kind {
            ExprKind::Name(sym) => !self.is_local(*sym) && self.names_type(*sym),
            ExprKind::Unit | ExprKind::Type(_) => true,
            ExprKind::Ref(_, a) => self.looks_like_type(*a),
            ExprKind::Tuple(elems) => elems.iter().all(|e| self.looks_like_type(*e)),
            ExprKind::Index(..) | ExprKind::TypeArgs(..) => self
                .bracketed(e)
                .is_some_and(|(name, _)| self.names_type(name.sym)),
            _ => false,
        }
    }

    /// The type argument `e`, which parsed as an expression, as a written
    /// type. E0236 for an expression that isn't one.
    fn type_expr(&mut self, e: ExprId) -> Option<TypeExpr> {
        let span = self.span(e);
        let kind = match &self.m.expr(e).kind {
            ExprKind::Name(sym) => TypeExprKind::Named(*sym),
            ExprKind::Unit => TypeExprKind::Unit,
            ExprKind::Tuple(elems) => TypeExprKind::Tuple(self.type_exprs(elems)?),
            ExprKind::Ref(mutable, a) => TypeExprKind::Ref(*mutable, Box::new(self.type_expr(*a)?)),
            ExprKind::Index(base, _) | ExprKind::TypeArgs(base, _)
                if matches!(self.m.expr(*base).kind, ExprKind::Name(_)) =>
            {
                let ExprKind::Name(sym) = self.m.expr(*base).kind else {
                    unreachable!()
                };
                let args = match &self.m.expr(e).kind {
                    ExprKind::TypeArgs(_, items) => self.type_exprs(items)?,
                    ExprKind::Index(_, item) => vec![self.type_expr(*item)?],
                    _ => unreachable!(),
                };
                let span = self.span(*base);
                TypeExprKind::Generic(Ident { sym, span }, args)
            }
            ExprKind::Type(t) => return Some(t.clone()),
            _ => {
                self.err(
                    Diagnostic::error("E0236", "a type argument must be a type")
                        .primary(span, "this isn't a type"),
                );
                return None;
            }
        };
        Some(TypeExpr { kind, span })
    }

    fn type_exprs(&mut self, es: &[ExprId]) -> Option<Vec<TypeExpr>> {
        es.iter().map(|&e| self.type_expr(e)).collect()
    }

    /// The type argument `e` of a function; `Ty::ERROR` after an error.
    pub(crate) fn type_arg(&mut self, e: ExprId) -> Ty {
        match self.type_expr(e) {
            Some(t) => self.resolve_type_at(&t, TypePos::Arg),
            None => Ty::ERROR,
        }
    }

    /// If `e` names a type rather than a variable, that type: `Point`,
    /// `Self`, `Stack` or `Stack[int]`. Reports errors in type arguments,
    /// so call it once for each expression.
    pub(crate) fn type_ref(&mut self, e: ExprId) -> Option<TypeRef> {
        let Some((name, _)) = self.bracketed(e) else {
            return self.named_type(e);
        };
        if !self.names_type(name.sym) {
            return None;
        }
        self.type_exprs.insert(e);
        self.t.expr_ty[e.0 as usize] = Ty::UNIT;
        let ty = match self.type_expr(e) {
            Some(t) => self.resolve_type_at(&t, TypePos::Arg),
            None => Ty::ERROR,
        };
        Some(TypeRef::Ty(ty))
    }

    /// `type_ref` for a plain name.
    pub(crate) fn named_type(&self, e: ExprId) -> Option<TypeRef> {
        let ExprKind::Name(sym) = self.m.expr(e).kind else {
            return None;
        };
        if self.is_local(sym) {
            return None;
        }
        if self.name(sym) == "Self" {
            return self.self_ty.map(TypeRef::Ty);
        }
        match self.type_param(sym) {
            Some(ty) => Some(TypeRef::Ty(ty)),
            None => self.type_by_name.get(&sym).copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use super::*;
    use crate::{CallRes, MethodRes, check};

    /// Used by the programs below.
    const DECLS: &str = "\
type Cell[T] struct { v: T }
type Pair[A, B] struct { a: A, b: B }
type Opt[T] enum { No, Yes(x: T) }
type Sorted[T: Ord] struct { items: Vec[T] }
type Pt struct { x: int }
fn id[T](x: T) -> T { x }
fn none[T]() -> Option[T] { None }
fn pick[T](a: T, b: T) -> T { a }
fn takes[T](x: &T) {}
fn two[A, B](a: A, b: B) {}
fn dup[T: Copy](x: T) -> (T, T) { (x, x) }
fn all[T](v: &Vec[T]) {}
fn cell[T](c: Cell[T]) {}
fn main() {}
impl[T] Cell[T] {
    fn new(v: T) -> Self { Self { v } }
    fn with[U](&self, u: U) {}
}
impl[T: Ord] Cell[T] { fn less(&self, o: &T) -> bool { self.v < *o } }
";

    /// The type arguments recorded for the calls in `src`, in the order
    /// of the calls' ends, as `callee: arguments`. Every call of a generic
    /// function must have them.
    fn type_args(src: &str) -> Vec<String> {
        let start = DECLS.len() as u32;
        let src = format!("{DECLS}{src}");
        let file = SourceFile::new("t.fe", src.clone());
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = check(&m, &interner, &mut diags);
        let msgs: Vec<_> = diags.iter().map(|d| &d.message).collect();
        assert!(msgs.is_empty(), "{msgs:?} in:\n{src}");
        let mut out = vec![];
        for i in 0..m.exprs.len() as u32 {
            let e = ExprId(i);
            let callee = match &m.expr(e).kind {
                ExprKind::Call(callee, _) => match t.call_res(&m, e, *callee) {
                    CallRes::Fn(id) => Some(id),
                    CallRes::Variant(..)
                    | CallRes::Builtin(_)
                    | CallRes::Unresolved
                    | CallRes::Expr(_) => None,
                },
                _ => match t.method.get(&e) {
                    Some(&(MethodRes::Method(id) | MethodRes::Assoc(id))) => Some(id),
                    _ => None,
                },
            };
            let args = t.type_args.get(&e);
            let expected = callee.map_or(0, |id| t.fns[id.0 as usize].generics.len());
            assert_eq!(args.map_or(0, |a| a.len()), expected, "in:\n{src}");
            let span = m.expr(e).span;
            if let Some(args) = args
                && span.lo >= start
            {
                let args: Vec<_> = args.iter().map(|&a| t.tcx.display(a)).collect();
                let text = &src[span.lo as usize..span.hi as usize];
                out.push(format!("{text}: {}", args.join(", ")));
            }
        }
        out
    }

    /// The error codes of `src`, and the text of all its messages.
    fn errors(src: &str) -> (Vec<&'static str>, String) {
        let file = SourceFile::new("t.fe", format!("{DECLS}{src}"));
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        assert!(!diags.has_errors(), "parse errors in:\n{src}");
        check(&m, &interner, &mut diags);
        let mut text = String::new();
        for d in diags.iter() {
            let labels = d.labels.iter().map(|l| &l.message);
            for line in [&d.message].into_iter().chain(labels) {
                text.push_str(&format!("{line}\n"));
            }
            for line in d.notes.iter().chain(&d.hints) {
                text.push_str(&format!("{line}\n"));
            }
        }
        (diags.iter().map(|d| d.code).collect(), text)
    }

    #[test]
    fn inferred_type_arguments() {
        for (body, expected) in [
            ("id(1);", "id(1): i64"),
            ("id(\"a\");", "id(\"a\"): String"),
            ("id(());", "id(()): ()"),
            // A typed operand decides for a literal on either side.
            ("pick(1, n);", "pick(1, n): u8"),
            ("pick(n, 1);", "pick(n, 1): u8"),
            // `None` and an empty vector wait for the others.
            ("pick(None, Some(n));", "pick(None, Some(n)): Option[u8]"),
            ("pick(vec[], vec[n]);", "pick(vec[], vec[n]): Vec[u8]"),
            // The expected type comes before literals and after operands.
            ("let x: u8 = id(1);", "id(1): u8"),
            ("let x: Option[Pt] = none();", "none(): Pt"),
            ("let x: Option[u8] = id(None);", "id(None): Option[u8]"),
            // Through references and boxes, as for other functions.
            ("takes(p);", "takes(p): Pt"),
            ("takes(&n);", "takes(&n): u8"),
            ("all(bv);", "all(bv): String"),
            // One of several.
            ("two(n, \"a\");", "two(n, \"a\"): u8, String"),
            // An operand that never returns says nothing.
            ("pick(panic(\"\"), n);", "pick(panic(\"\"), n): u8"),
            ("id(panic(\"\"));", "id(panic(\"\")): ()"),
            // Methods: the type's parameters, then the method's.
            ("Cell.new(n);", "Cell.new(n): u8"),
            ("let c: Cell[u8] = Cell.new(1);", "Cell.new(1): u8"),
            ("c.with(n);", "c.with(n): String, u8"),
        ] {
            let src = format!(
                "fn f(n: u8, p: &Pt, bv: &Box[Vec[String]], c: &Cell[String]) {{ {body} }}"
            );
            assert_eq!(type_args(&src), [expected], "{body}");
        }
    }

    #[test]
    fn written_type_arguments() {
        for (body, expected) in [
            ("id[u8](1);", "id[u8](1): u8"),
            ("none[(int, Pt)]();", "none[(int, Pt)](): (i64, Pt)"),
            ("none[Cell[Pt]]();", "none[Cell[Pt]](): Cell[Pt]"),
            ("none[()]();", "none[()](): ()"),
            ("two[u8, i8](1, 2);", "two[u8, i8](1, 2): u8, i8"),
            ("Cell[u8].new(1);", "Cell[u8].new(1): u8"),
            // A local variable isn't a type, and `Pt` isn't a variable.
            ("let int = 1; id[int](2);", "id[int](2): i64"),
        ] {
            let src = format!("fn f() {{ {body} }}");
            assert_eq!(type_args(&src), [expected], "{body}");
        }
    }

    #[test]
    fn type_arguments_in_generic_bodies() {
        // A function may call itself with its own parameters, and with
        // types made from them.
        assert_eq!(
            type_args("fn r[T](x: T, y: T, c: Cell[T]) { c.with(true); r(y, x, c) }"),
            ["c.with(true): T, bool", "r(y, x, c): T"]
        );
        assert_eq!(
            type_args("fn r[A, B](a: A, b: B) { r(b, a) }"),
            ["r(b, a): B, A"]
        );
        assert_eq!(
            type_args("fn r[T](x: T) { r(Some(x)) }"),
            ["r(Some(x)): Option[T]"]
        );
        assert_eq!(
            type_args(
                "impl[X, Y] Pair[X, Y] { fn m[Z](&self, z: Z) { self.m(1); two(Self.k(), z) } fn k() -> int { 1 } }"
            ),
            [
                "self.m(1): X, Y, i64",
                "Self.k(): X, Y",
                "two(Self.k(), z): i64, Z"
            ]
        );
    }

    #[test]
    fn generic_programs() {
        for src in [
            // Bounds on a method, on a type, and through `Copy`.
            "fn f[T: Ord](c: Cell[T], t: T) { c.less(&t); }",
            "impl[T: Ord + Copy] Sorted[T] { fn first(&self) -> T { self.items[0] } }",
            "fn c[T: Clone](x: &T) -> T { x.clone() }\nfn f[T: Copy](x: &Vec[T]) { c(x); }",
            "impl[T: Copy] Cell[T] { fn get(&self) -> T { self.v } }",
            // What needs no bound.
            "fn f[T](a: &T, b: T) { println(\"{:?} {:?}\", a, b) }",
            "fn f[T](a: &mut Vec[T]) -> Vec[T] { std.mem.take(a) }",
            "fn f[T](a: &mut T, b: &mut T) { std.mem.swap(a, b) }",
            // `impl` may name the parameters differently.
            "type S[X] struct { x: X }\nimpl[T] S[T] { fn a(x: T) -> S[T] { S { x } } }",
            // A parameter no field uses has to be given.
            "type Id[T] struct { n: int }\nfn f() { let s = Id[bool] { n: 1 }; let t: Id[int] = Id { n: 1 } }",
            // Patterns take the arguments from the matched value.
            "fn f(o: Opt[Pair[u8, String]]) -> u8 { match o { Yes(Pair { a, b }) => a, No => 0 } }",
            "fn f[T](o: Opt[T], d: T) -> T { match o { Opt.Yes(x) => x, Opt.No => d } }",
            // Growth is fine as long as it ends.
            "type D[A, B] struct { x: Option[Box[D[B, A]]] }",
            "type D[T] struct { t: T, x: Option[Box[D[T]]] }\nfn f(d: D[D[int]]) {}",
            // Local variables hide functions and types, also in brackets.
            "fn f(v: Vec[int]) { let int = 0; v[int]; }",
            // Operands without a value.
            "fn f() -> String { id(return \"x\") }",
            "fn f() { dup(panic(\"\")); Opt.Yes(panic(\"\")); Cell { v: panic(\"\") }; }",
        ] {
            assert_eq!(errors(src), (vec![], String::new()), "in:\n{src}");
        }
    }

    #[test]
    fn messages_name_the_parameter_and_the_bound() {
        for (src, code, parts) in [
            (
                "fn f() { dup(\"s\"); }",
                "E0241",
                vec![
                    "`String` doesn't implement `Copy`",
                    "`T: Copy` of function `dup`",
                ],
            ),
            (
                "fn f(s: Sorted[String]) {}",
                "E0241",
                vec![
                    "`String` doesn't implement `Ord`",
                    "`T: Ord` of type `Sorted`",
                ],
            ),
            (
                "fn f[T](x: T) { dup(x); }",
                "E0241",
                vec!["`T` doesn't implement `Copy`", "add a bound: `T: Copy`"],
            ),
            (
                "fn f[T](x: &T) { x.clone(); }",
                "E0225",
                vec!["add a bound: `T: Clone`"],
            ),
            (
                "fn f[T](x: T, y: T) { x == y; }",
                "E0219",
                vec!["add a bound: `T: Eq`"],
            ),
            (
                "fn f[T](x: T, y: T) { x < y; }",
                "E0219",
                vec!["add a bound: `T: Ord`"],
            ),
            (
                "fn f() { none(); }",
                "E0237",
                vec!["`T`", "`none[int](..)`"],
            ),
            (
                "fn f(r: &int) { id(r); }",
                "E0310",
                vec!["this makes `T` a `&i64`"],
            ),
            ("impl Cell[int] {}", "E0243", vec!["impl[T] Cell[T]"]),
        ] {
            let (codes, text) = errors(src);
            assert_eq!(codes, [code], "in:\n{src}\n{text}");
            for part in parts {
                assert!(text.contains(part), "no {part:?} in:\n{text}");
            }
        }
    }

    /// The types of one long chain: none needs many others, all together
    /// do. The error is about the program, and reported once.
    #[test]
    fn too_many_types_in_all() {
        let n = 300;
        let mut src = String::new();
        for i in 0..n {
            src += &format!("type C{i}[X] struct {{ x: Vec[C{}[Vec[X]]] }}\n", i + 1);
        }
        src += &format!("type C{n}[X] struct {{ x: X }}\n");
        src += "fn f(c: C0[int]) -> int { c.x[0].x.len() }";
        let (codes, text) = errors(&src);
        assert_eq!(codes, ["E0242"], "{text}");
        assert!(text.contains("more than 20000 types"), "{text}");
        assert!(text.contains(&format!("made from `C{n}`")), "{text}");
    }

    #[test]
    fn bounds_are_not_suggested_where_they_do_not_help() {
        for src in [
            "fn f[T](x: T, y: T) { x + y; }",
            "fn f(p: Pt, q: Pt) { p == q; }",
            "fn f[T](x: &T) { x.len(); }",
        ] {
            let (_, text) = errors(src);
            assert!(!text.contains("add a bound"), "{text}");
        }
    }
}
