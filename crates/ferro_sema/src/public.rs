//! What a `pub` declaration may name: public types and traits only (E0506).
//! Otherwise other packages could hold a value whose type they can't write.
//!
//! This goes by the source. A path into another package is public already,
//! or it is an error by itself, so what is left are the package's own names.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::Bound;
use crate::check::Checker;
use crate::generics::{TypeRef, impl_type};

/// The names of types and traits in a declaration, in order.
#[derive(Default)]
struct Mentioned(Vec<Path>);

impl Mentioned {
    fn ty(&mut self, t: &TypeExpr) {
        match &t.kind {
            TypeExprKind::Named(path) | TypeExprKind::Dyn(path) => self.0.push(*path),
            TypeExprKind::Unit | TypeExprKind::Never => {}
            TypeExprKind::Tuple(ts) => ts.iter().for_each(|t| self.ty(t)),
            TypeExprKind::Ref(_, t) => self.ty(t),
            TypeExprKind::Generic(path, args) => {
                self.0.push(*path);
                args.iter().for_each(|t| self.ty(t));
            }
            TypeExprKind::Fn { params, ret, .. } => {
                params.iter().for_each(|t| self.ty(t));
                ret.iter().for_each(|t| self.ty(t));
            }
        }
    }

    fn bounds(&mut self, generics: &[GenericParam]) {
        self.0.extend(generics.iter().flat_map(|g| &g.bounds));
    }

    fn signature(&mut self, f: &FnDecl) {
        self.bounds(&f.generics);
        f.params.iter().for_each(|p| self.ty(&p.ty));
        f.ret.iter().for_each(|t| self.ty(t));
    }
}

impl Checker<'_> {
    pub(crate) fn check_public_signatures(&mut self) {
        for (i, item) in self.m.items.iter().enumerate() {
            let mut names = Mentioned::default();
            match item {
                Item::Fn(f) if f.public => {
                    names.signature(f);
                    self.enter(i);
                    self.only_public(names, "the public function", f.name.sym);
                }
                Item::Struct(st) if st.public => {
                    names.bounds(&st.generics);
                    let fields = st.fields.iter().filter(|f| f.public);
                    fields.for_each(|f| names.ty(&f.ty));
                    self.enter(i);
                    self.only_public(names, "the public type", st.name.sym);
                }
                Item::Enum(en) if en.public => {
                    names.bounds(&en.generics);
                    let fields = en.variants.iter().flat_map(|v| &v.fields);
                    fields.for_each(|f| names.ty(&f.ty));
                    self.enter(i);
                    self.only_public(names, "the public type", en.name.sym);
                }
                Item::Trait(t) if t.public => {
                    t.fns.iter().for_each(|f| names.signature(f));
                    self.enter(i);
                    self.only_public(names, "the public trait", t.name.sym);
                }
                Item::Impl(imp) if imp.trait_name.is_some() => {
                    self.enter(i);
                    self.check_public_impl(imp);
                }
                Item::Impl(imp) => {
                    self.enter(i);
                    self.check_public_methods(imp);
                }
                Item::Fn(_) | Item::Struct(_) | Item::Enum(_) | Item::Trait(_) => {}
            }
        }
    }

    /// The bounds of an impl of a public trait for a public type decide where
    /// other packages can use it.
    fn check_public_impl(&mut self, imp: &ImplDecl) {
        let has_bounds = imp.generics.iter().any(|g| !g.bounds.is_empty());
        let Some(of) = imp.trait_name.filter(|_| has_bounds) else {
            return;
        };
        let private_trait = match self.find_trait(of) {
            Some(Bound::User(t)) => !self.t.tcx.trait_def(t).home.public,
            Some(_) | None => false,
        };
        let (TypeExprKind::Named(ty) | TypeExprKind::Generic(ty, _)) = imp.ty.kind else {
            return;
        };
        if private_trait || self.private_name(ty).is_some() {
            return;
        }
        let mut names = Mentioned::default();
        names.bounds(&imp.generics);
        self.only_public(names, "an impl of the public trait", of.name.sym);
    }

    fn check_public_methods(&mut self, imp: &ImplDecl) {
        if !imp.fns.iter().any(|f| f.public) {
            return;
        }
        let (ty, _) = impl_type(imp);
        // The methods of a private type are out of reach, `pub` or not.
        if self.find_type(ty).is_none() || self.private_name(ty).is_some() {
            return;
        }
        let mut names = Mentioned::default();
        names.bounds(&imp.generics);
        self.only_public(names, "an impl with public functions for", ty.name.sym);
        for f in imp.fns.iter().filter(|f| f.public) {
            let mut names = Mentioned::default();
            names.signature(f);
            self.only_public(names, "the public function", f.name.sym);
        }
    }

    /// E0506 for each private type or trait in `names`, which `decl` mentions:
    /// "the public function" before its name `sym`.
    fn only_public(&mut self, names: Mentioned, decl: &str, sym: Symbol) {
        let mut seen = vec![];
        for path in names.0 {
            let Some((what, span)) = self.private_name(path) else {
                continue;
            };
            if seen.contains(&path.name.sym) {
                continue;
            }
            seen.push(path.name.sym);
            let (text, of) = (self.name(path.name.sym), self.name(sym));
            let msg = format!("{decl} `{of}` mentions the private {what} `{text}`");
            let hint = match what {
                "type" => format!("make `{text}` public too, or hide it in a private field"),
                _ => format!("make `{text}` public too"),
            };
            self.err(
                Diagnostic::error("E0506", msg)
                    .primary(path.span(), "other packages can't name it")
                    .secondary(span, format!("`{text}` is declared here without `pub`"))
                    .hint(hint),
            );
        }
    }

    /// If `path` is a type or trait of this package without `pub`: which of
    /// the two, and where it is declared.
    fn private_name(&self, path: Path) -> Option<(&'static str, Span)> {
        if path.package.is_some() {
            return None;
        }
        match self.find_type(path) {
            Some(TypeRef::Ty(_) | TypeRef::Template(_)) => {
                let decl = self.names().type_spans.get(&path.name.sym)?;
                (!decl.public).then_some(("type", decl.span))
            }
            None => match self.find_trait(path)? {
                Bound::User(t) => {
                    let def = self.t.tcx.trait_def(t);
                    (!def.home.public).then_some(("trait", def.span))
                }
                _ => None,
            },
        }
    }
}
