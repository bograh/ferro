//! Declarations of traits and of impls of traits: which impls are allowed,
//! and whether an impl fits its trait. The tables they fill are in
//! `traits`.
//!
//! The order matters. A field of type `Map[P, int]` asks whether `P`
//! implements `Hash`, so the headers of all impls are known before the
//! types of fields are resolved. The functions come last, because their
//! signatures can mention any type.

use std::collections::HashMap;

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, is_builtin_type_name};
use crate::packages::PathKind;
use crate::{
    Bound, FnId, FnSig, FnSource, Home, ImplDef, ImplId, Missing, Op, ParamDef, ParamId, TraitDef,
    TraitId, TraitItem, TraitMethod, Ty, TyKind,
};

/// What a method must look like in an impl.
struct Wanted {
    name: String,
    sym: Option<Symbol>,
    receiver: Option<ReceiverKind>,
    sig: FnSig,
    /// Where the trait declares it, for a trait of the program.
    span: Option<Span>,
    /// Whether an impl may leave it out.
    optional: bool,
    /// It has type parameters, which isn't supported and reported already.
    generic: bool,
}

/// An `impl Trait for Type` block of the program.
pub(crate) struct TraitImpl {
    /// `None` after an error in the header.
    id: Option<ImplId>,
    /// The type; `Ty::ERROR` after an error.
    ty: Ty,
    params: Vec<ParamId>,
    /// The names of `params`.
    type_params: Vec<(Symbol, Ty)>,
    /// Its functions, once they are collected.
    fns: Vec<FnId>,
}

impl Checker<'_> {
    // ----- names ---------------------------------------------------------

    /// Declares the traits of the program, without their methods. The names
    /// of all types are known already.
    pub(crate) fn collect_trait_names(&mut self) {
        for (i, item) in self.m.items.iter().enumerate() {
            let Item::Trait(t) = item else {
                continue;
            };
            self.enter(i);
            if self.trait_name_taken(t.name) {
                continue;
            }
            let id = self.t.tcx.next_trait();
            let self_param = self.t.tcx.add_param(ParamDef {
                name: "Self".to_string(),
                span: t.name.span,
                bounds: vec![Bound::User(id)],
            });
            self.t.tcx.add_trait(TraitDef {
                name: self.name(t.name.sym).to_string(),
                span: t.name.span,
                home: Home {
                    package: self.package,
                    public: t.public,
                },
                self_param,
                methods: vec![],
            });
            self.names_mut().traits.insert(t.name.sym, id);
            self.trait_items.insert(i, id);
        }
    }

    /// Reports E0212 and returns true if `name` can't be the name of a new
    /// trait.
    fn trait_name_taken(&mut self, name: Ident) -> bool {
        let text = self.name(name.sym).to_string();
        let redefined = |prev: Span| {
            let msg = format!("the name `{text}` is defined multiple times");
            Diagnostic::error("E0212", msg)
                .primary(name.span, "redefined here")
                .secondary(prev, "first defined here")
        };
        let d = if is_builtin_type_name(&text) || Bound::builtin(&text).is_some() {
            let what = match Bound::builtin(&text) {
                Some(_) => "trait",
                None => "type",
            };
            Diagnostic::error("E0212", format!("the name `{text}` is a built-in {what}"))
                .primary(name.span, "can't be used as a trait name")
                .hint("choose another name for this trait")
        } else if let Some(prev) = self.names().type_spans.get(&name.sym) {
            redefined(prev.span)
        } else if let Some(&prev) = self.names().traits.get(&name.sym) {
            redefined(self.t.tcx.trait_def(prev).span)
        } else {
            return false;
        };
        self.err(d);
        true
    }

    /// The trait written as `name` in the header of an impl.
    fn trait_named(&mut self, name: Path) -> Option<Bound> {
        if !self.check_path(name, PathKind::Trait) {
            return None;
        }
        if let Some(b) = self.find_trait(name) {
            return Some(b);
        }
        let text = self.path_text(name);
        let d = match self.type_not_trait(name) {
            Some(d) => d,
            None => {
                let msg = format!("cannot find trait `{text}` in this scope");
                let d = Diagnostic::error("E0204", msg).primary(name.span(), "not found");
                self.similar_name_hint(d, name.name.sym, self.trait_names())
            }
        };
        self.err(d);
        None
    }

    /// E0260 if `name`, which should be a trait, is a type.
    pub(crate) fn type_not_trait(&self, name: Path) -> Option<Diagnostic> {
        let text = self.path_text(name);
        let own = is_builtin_type_name(&text) || self.type_param(name.name.sym).is_some();
        let is_type = self.is_declared_type(name) || (own && name.package.is_none());
        is_type.then(|| {
            Diagnostic::error("E0260", format!("`{text}` is a type, not a trait"))
                .primary(name.span(), "expected a trait")
        })
    }

    /// The traits that the package declares, in order, for hints.
    pub(crate) fn own_traits(&self) -> Vec<TraitId> {
        let mut traits: Vec<TraitId> = self.names().traits.values().copied().collect();
        traits.sort();
        traits
    }

    /// The names of all traits, for hints.
    pub(crate) fn trait_names(&self) -> Vec<&str> {
        let user = self.names().traits.keys().map(|&s| self.name(s));
        user.chain(Bound::BUILTIN.map(|(name, _)| name)).collect()
    }

    // ----- headers -------------------------------------------------------

    /// Declares the impls of traits, without their functions. The program's
    /// types are declared, but have no fields yet.
    pub(crate) fn collect_impl_headers(&mut self) {
        for (i, item) in self.m.items.iter().enumerate() {
            let Item::Impl(imp) = item else {
                continue;
            };
            let Some(name) = imp.trait_name else {
                continue;
            };
            self.enter(i);
            let params = self.declare_type_params(&imp.generics);
            let bound = self.trait_named(name);
            let mut ty = self.impl_target(imp, bound, &params);
            if let Some(bound) = bound
                && ty != Ty::ERROR
                && !self.may_implement(imp, bound, ty)
            {
                ty = Ty::ERROR;
            }
            let id = match bound {
                Some(bound) if ty != Ty::ERROR => self.add_impl(ImplDef {
                    bound,
                    params: params.clone(),
                    ty,
                    span: name.span().to(imp.ty.span),
                    methods: vec![],
                }),
                _ => None,
            };
            let imp = TraitImpl {
                id,
                ty,
                params,
                type_params: std::mem::take(&mut self.type_params),
                fns: vec![],
            };
            self.trait_impls.insert(i, imp);
        }
    }

    fn add_impl(&mut self, def: ImplDef) -> Option<ImplId> {
        let (bound, ty, span) = (def.bound, def.ty, def.span);
        match self.t.tcx.add_impl(def) {
            Ok(id) => Some(id),
            Err(prev) => {
                let (name, ty) = (self.t.tcx.bound_name(bound), self.ctor_name(ty));
                let msg = format!("the trait `{name}` is implemented twice for `{ty}`");
                let d = Diagnostic::error("E0265", msg)
                    .primary(span, "implemented again here")
                    .secondary(self.t.tcx.impl_def(prev).span, "first implemented here");
                self.err(d);
                None
            }
        }
    }

    /// Whether `ty` is a struct or enum of the package that is being checked.
    pub(crate) fn is_own_type(&self, ty: Ty) -> bool {
        let def = self.t.tcx.adt_of(ty).map(|(_, def)| def);
        def.is_some_and(|def| def.home.is_some() && self.t.tcx.is_near(def.home))
    }

    /// E0266 for `impl path { .. }` if the type is another package's.
    /// Returns true if it is.
    pub(crate) fn is_foreign_impl(&mut self, imp: &ImplDecl, path: Path) -> bool {
        if path.package.is_none() || self.find_type(path).is_none() {
            return false;
        }
        let text = self.path_text(path);
        let msg = format!("methods of `{text}` can only be defined in its own package");
        self.err(
            Diagnostic::error("E0266", msg)
                .primary(imp.ty.span, "a type of another package")
                .hint(format!(
                    "write a function that takes a `&{text}`, or declare a trait here and implement it for `{text}`"
                )),
        );
        true
    }

    /// Whether `imp`, an impl of `bound` for `ty`, may stand in this package:
    /// it must be the one of the trait or the one of the type (E0266
    /// otherwise). Then two packages that don't know each other can't have
    /// the same impl.
    fn may_implement(&mut self, imp: &ImplDecl, bound: Bound, ty: Ty) -> bool {
        let own_trait = match bound {
            Bound::User(t) => self.t.tcx.is_near(Some(self.t.tcx.trait_def(t).home)),
            _ => false,
        };
        let (_, def) = self.t.tcx.adt_of(ty).unzip();
        let builtin_type = def.is_none_or(|def| def.home.is_none());
        // Built-in traits for built-in types are ruled out already.
        if own_trait || self.is_own_type(ty) {
            return true;
        }
        let (name, of) = (self.ctor_name(ty), self.t.tcx.bound_name(bound));
        let msg = format!("`{of}` can't be implemented for `{name}` in this package");
        let d = Diagnostic::error("E0266", msg);
        self.err(match (bound, builtin_type) {
            (Bound::User(_), true) => d
                .primary(imp.ty.span, "a built-in type, for a trait of another package")
                .hint(format!("move the impl to the package of `{of}`, or wrap the `{name}` in a struct of your own")),
            (Bound::User(_), false) => d
                .primary(imp.ty.span, "neither the trait nor the type is declared here")
                .hint(format!("move the impl to the package of `{of}` or of `{name}`, or wrap the `{name}` in a struct of your own")),
            _ => d
                .primary(imp.ty.span, "a type of another package")
                .hint(format!("move the impl to the package of `{name}`, or wrap the `{name}` in a struct of your own")),
        });
        false
    }

    /// The type `ty` without its type arguments, for messages: `Vec`.
    fn ctor_name(&self, ty: Ty) -> String {
        match self.t.tcx.kind(ty) {
            TyKind::Vec(_) => "Vec".to_string(),
            TyKind::Box(_) => "Box".to_string(),
            TyKind::Rc(_) => "Rc".to_string(),
            TyKind::Task(_) => "Task".to_string(),
            TyKind::Mutex(_) => "Mutex".to_string(),
            _ => match self.decl_of(ty) {
                Some(decl) => self.decl_name(decl),
                None => self.ty_name(ty),
            },
        }
    }

    /// The type that `imp`, an impl of the trait `bound` with the type
    /// parameters `params`, is for. An impl covers every type that is made
    /// with the same constructor, so its type arguments are parameters
    /// (E0266 otherwise). Then there is one impl at most for each type, and
    /// finding it takes no search.
    fn impl_target(&mut self, imp: &ImplDecl, bound: Option<Bound>, params: &[ParamId]) -> Ty {
        let span = imp.ty.span;
        let not_allowed = |msg: &str| Diagnostic::error("E0266", msg).primary(span, "not allowed");
        let fn_type = |error: &dyn Fn(&str) -> Diagnostic| {
            error("a trait can't be implemented for a function type")
                .hint("put the function in a struct, and implement it for that")
        };
        let is_fn = |t: &TypeExpr| matches!(t.kind, TypeExprKind::Fn { .. });
        match &imp.ty.kind {
            TypeExprKind::Ref(_, inner) if is_fn(inner) => {
                self.err(fn_type(&not_allowed));
                return Ty::ERROR;
            }
            TypeExprKind::Ref(..) => {
                let msg = "a trait can't be implemented for a reference";
                self.err(not_allowed(msg).hint(
                    "implement it for the type itself; method calls look through references",
                ));
                return Ty::ERROR;
            }
            TypeExprKind::Dyn(_) => {
                self.err(not_allowed("a trait can't be implemented for a `dyn` type"));
                return Ty::ERROR;
            }
            TypeExprKind::Fn { .. } => {
                self.err(fn_type(&not_allowed));
                return Ty::ERROR;
            }
            TypeExprKind::Named(_)
            | TypeExprKind::Unit
            | TypeExprKind::Tuple(_)
            | TypeExprKind::Generic(..)
            | TypeExprKind::Never => {}
        }
        let ty = self.resolve_type(&imp.ty);
        if self.t.tcx.dyn_inside(ty).is_some() {
            self.err(
                not_allowed("a trait can't be implemented for a box or an `Rc` of a `dyn` type")
                    .hint(
                        "implement it for the types that become one, or for a struct that holds it",
                    ),
            );
            return Ty::ERROR;
        }
        let bad_params = params.iter().any(|p| self.bad_params.contains(p));
        if bad_params || self.t.tcx.has_error(ty) {
            return Ty::ERROR;
        }
        if let TyKind::Param(_) = self.t.tcx.kind(ty) {
            let msg = "a trait can't be implemented for every type at once";
            self.err(
                not_allowed(msg)
                    .hint("write an impl for each type that needs one, or a generic function"),
            );
            return Ty::ERROR;
        }
        let name = self.ctor_name(ty);
        let (_, def) = self.t.tcx.adt_of(ty).unzip();
        let user_type = def.is_some_and(|def| def.home.is_some());
        match bound {
            Some(Bound::Copy) => {
                let msg = "programs can't implement `Copy`";
                self.err(not_allowed(msg).note(
                    "numbers, `bool`, `char`, `()` and tuples of these are copied; other values are moved, or copied with `.clone()`",
                ));
                return Ty::ERROR;
            }
            Some(
                b @ (Bound::Clone
                | Bound::Eq
                | Bound::Ord
                | Bound::Hash
                | Bound::Display
                | Bound::Drop),
            ) if !user_type => {
                let bound = self.t.tcx.bound_name(b);
                let msg = format!(
                    "the built-in trait `{bound}` can't be implemented for the built-in type `{name}`"
                );
                self.err(not_allowed(&msg).hint(format!(
                    "wrap the `{name}` in a struct, and implement it for that"
                )));
                return Ty::ERROR;
            }
            Some(_) | None => {}
        }
        let args = self.t.tcx.parts(self.t.tcx.kind(ty)).to_vec();
        let mut found = vec![];
        for &arg in &args {
            match self.t.tcx.kind(arg) {
                TyKind::Param(p) if !found.contains(p) => found.push(*p),
                _ => {
                    let what = match self.t.tcx.kind(arg) {
                        TyKind::Param(_) => {
                            format!("only where two type arguments of `{name}` are the same")
                        }
                        _ => format!("only for `{}`", self.ty_name(ty)),
                    };
                    let msg = format!("a trait can't be implemented {what}");
                    let names = ["T", "U", "V", "W"].into_iter().map(str::to_string);
                    let more = (4..).map(|i| format!("T{i}"));
                    let names: Vec<String> = names.chain(more).take(args.len()).collect();
                    let list = names.join(", ");
                    let general = match self.t.tcx.kind(ty) {
                        TyKind::Tuple(_) if args.len() == 1 => format!("({list},)"),
                        TyKind::Tuple(_) => format!("({list})"),
                        _ => format!("{name}[{list}]"),
                    };
                    let of = self.path_text(imp.trait_name.expect("an impl of a trait"));
                    self.err(
                        Diagnostic::error("E0266", msg)
                            .primary(span, "each type argument must be its own type parameter")
                            .hint(format!(
                                "write `impl[{list}] {of} for {general}`, or wrap the type in a struct"
                            )),
                    );
                    return Ty::ERROR;
                }
            }
        }
        for (p, g) in params.iter().zip(&imp.generics) {
            if !found.contains(p) {
                let text = self.name(g.name.sym).to_string();
                let msg = format!("the type parameter `{text}` isn't part of the type");
                self.err(
                    Diagnostic::error("E0243", msg)
                        .primary(g.name.span, "nothing says what it is")
                        .secondary(span, format!("the impl is for `{}`", self.ty_name(ty))),
                );
                return Ty::ERROR;
            }
        }
        ty
    }

    // ----- functions -----------------------------------------------------

    /// Collects the functions of the trait `decl`, which is item `item`.
    /// `Self` is a type parameter in them, with the trait as its bound.
    pub(crate) fn collect_trait(&mut self, item: usize, decl: &TraitDecl) {
        let Some(&id) = self.trait_items.get(&item) else {
            return;
        };
        let self_param = self.t.tcx.trait_def(id).self_param;
        self.self_ty = Some(self.t.tcx.param_ty(self_param));
        let mut methods: Vec<TraitMethod> = vec![];
        for (index, f) in decl.fns.iter().enumerate() {
            let source = FnSource::Trait { item, index };
            let func = self.collect_fn(f, source, self.self_ty, &[self_param]);
            if let Some(prev) = methods.iter().find(|m| m.name == f.name.sym) {
                self.defined_twice(f, prev.func);
                continue;
            }
            self.t.fns[func.0 as usize].trait_item = Some(TraitItem::Decl(id, methods.len()));
            methods.push(TraitMethod {
                name: f.name.sym,
                func,
                default: f.body.is_some(),
            });
        }
        self.t.tcx.set_trait_methods(id, methods);
        self.self_ty = None;
    }

    /// Collects the functions of an impl of a trait, which is item `item`.
    pub(crate) fn collect_trait_impl(&mut self, item: usize, decl: &ImplDecl) {
        let mut imp = self.trait_impls.remove(&item).expect("a collected header");
        self.type_params = std::mem::take(&mut imp.type_params);
        self.self_ty = Some(imp.ty);
        for (index, f) in decl.fns.iter().enumerate() {
            let source = FnSource::Method { item, index };
            let func = self.collect_fn(f, source, Some(imp.ty), &imp.params);
            self.t.fns[func.0 as usize].trait_item = imp.id.map(TraitItem::Impl);
            let same = |g: &&FnId| self.t.fn_info(**g).name == f.name.sym;
            match imp.fns.iter().find(same) {
                Some(&prev) => self.defined_twice(f, prev),
                None => imp.fns.push(func),
            }
        }
        self.self_ty = None;
        self.type_params.clear();
        self.trait_impls.insert(item, imp);
    }

    fn defined_twice(&mut self, f: &FnDecl, prev: FnId) {
        let msg = format!("`{}` is defined multiple times", self.name(f.name.sym));
        self.err(
            Diagnostic::error("E0212", msg)
                .primary(f.name.span, "redefined here")
                .secondary(self.t.fn_info(prev).span, "first defined here"),
        );
    }

    // ----- whether an impl fits its trait --------------------------------

    /// Checks each impl against its trait, and records its functions. All
    /// functions are collected.
    pub(crate) fn check_trait_impls(&mut self) {
        let mut impls: Vec<(usize, TraitImpl)> = self.trait_impls.drain().collect();
        impls.sort_by_key(|(item, _)| *item);
        for (item, imp) in impls {
            self.enter(item);
            if let (Some(id), Item::Impl(decl)) = (imp.id, &self.m.items[item]) {
                self.check_trait_impl(id, decl, &imp.fns);
            }
        }
    }

    fn check_trait_impl(&mut self, id: ImplId, decl: &ImplDecl, fns: &[FnId]) {
        let def = self.t.tcx.impl_def(id).clone();
        let trait_text = self.t.tcx.bound_name(def.bound);
        let mut complete = true;
        let wanted = match def.bound {
            Bound::User(t) => {
                complete = !self.is_incomplete(t);
                self.wanted_by_trait(t, def.ty)
            }
            _ => {
                let op = def.bound.op().expect("a trait that can be implemented");
                vec![self.wanted_by_op(op, def.ty)]
            }
        };
        let mut ok = true;
        let mut methods = vec![None; wanted.len()];
        for &f in fns {
            let info = self.t.fn_info(f);
            let name = self.name(info.name);
            let matches = |w: &Wanted| match w.sym {
                Some(sym) => sym == info.name,
                None => w.name == name,
            };
            match wanted.iter().position(matches) {
                Some(n) => {
                    ok &= self.check_impl_fn(f, &wanted[n], &trait_text);
                    methods[n] = Some(f);
                }
                None if !complete => {}
                None => {
                    ok = false;
                    let msg = format!("the trait `{trait_text}` has no method `{name}`");
                    let d = Diagnostic::error("E0262", msg)
                        .primary(info.span, format!("not a part of `{trait_text}`"));
                    let names = wanted.iter().map(|w| w.name.as_str());
                    let d = self.similar_name_hint(d, info.name, names);
                    let ty = self.ctor_name(def.ty);
                    self.err(match self.decl_of(def.ty) {
                        Some(_) => d.hint(format!(
                            "methods that belong only to `{ty}` go into a block of their own, `impl {}`",
                            self.ty_name(def.ty)
                        )),
                        None => d,
                    });
                }
            }
        }
        let missing = |w: &(&Wanted, &Option<FnId>)| !w.0.optional && w.1.is_none();
        let missing: Vec<&Wanted> = wanted
            .iter()
            .zip(&methods)
            .filter(missing)
            .map(|(w, _)| w)
            .collect();
        if !missing.is_empty() && !decl.incomplete {
            ok = false;
            let names: Vec<String> = missing.iter().map(|w| format!("`{}`", w.name)).collect();
            let names = names.join(", ");
            let msg = format!(
                "`{}` lacks {names} of the trait `{trait_text}`",
                self.ty_name(def.ty)
            );
            let mut d =
                Diagnostic::error("E0261", msg).primary(def.span, format!("missing {names}"));
            for w in &missing {
                d = match w.span {
                    Some(span) => d.secondary(span, "declared here, without a body"),
                    None => d,
                };
            }
            self.err(d.hint(format!("add `{}`", self.sig_text(missing[0]))));
        }
        let own_version = methods.first() == Some(&None);
        self.t.tcx.set_impl_methods(id, methods);
        let Some(op) = def.bound.op().filter(|_| ok) else {
            return;
        };
        if own_version && !self.fields_have(op, &def) {
            return;
        }
        if op == Op::Drop {
            self.check_covers_every_instance(&def, decl);
        }
    }

    /// Whether the parser left out a part of the trait `t`.
    pub(crate) fn is_incomplete(&self, t: TraitId) -> bool {
        let of_t = self.trait_items.iter().find(|(_, id)| **id == t);
        match of_t.map(|(&item, _)| &self.m.items[item]) {
            Some(Item::Trait(decl)) => decl.incomplete,
            _ => false,
        }
    }

    /// The methods that the trait `t` wants from the type `ty`.
    fn wanted_by_trait(&mut self, t: TraitId, ty: Ty) -> Vec<Wanted> {
        let def = self.t.tcx.trait_def(t);
        let map = HashMap::from([(def.self_param, ty)]);
        let methods = def.methods.clone();
        let mut wanted = vec![];
        for m in methods {
            let info = self.t.fn_info(m.func).clone();
            let subst = |ty| self.t.tcx.subst(ty, &map);
            let params = info.sig.params.into_iter().map(subst).collect();
            let ret = self.t.tcx.subst(info.sig.ret, &map);
            wanted.push(Wanted {
                name: self.name(m.name).to_string(),
                sym: Some(m.name),
                receiver: info.receiver,
                sig: FnSig { params, ret },
                span: Some(info.span),
                optional: m.default,
                generic: self.fn_own_params(m.func) > 0,
            });
        }
        wanted
    }

    /// The method that the built-in trait of `op` wants from the type `ty`.
    fn wanted_by_op(&mut self, op: Op, ty: Ty) -> Wanted {
        Wanted {
            name: op.method().to_string(),
            sym: None,
            receiver: Some(op.receiver()),
            sig: self.t.tcx.op_sig(op, ty),
            span: None,
            optional: op.has_default(),
            generic: false,
        }
    }

    /// Whether the function `f` of an impl is what the trait wants (E0263):
    /// the same receiver, the same types, and no type parameters.
    fn check_impl_fn(&mut self, f: FnId, wanted: &Wanted, trait_text: &str) -> bool {
        let info = self.t.fn_info(f).clone();
        let generic = self.fn_own_params(f) > 0;
        let found = Wanted {
            name: wanted.name.clone(),
            sym: None,
            receiver: info.receiver,
            sig: info.sig,
            span: Some(info.span),
            optional: false,
            generic,
        };
        let types = |w: &Wanted| {
            let mut types = w.sig.params.clone();
            types.push(w.sig.ret);
            types
        };
        let (a, b) = (types(&found), types(wanted));
        // Reported where the type is written.
        if wanted.generic || a.iter().chain(&b).any(|ty| self.t.tcx.has_error(*ty)) {
            return false;
        }
        if !generic && found.receiver == wanted.receiver && a == b {
            return true;
        }
        let msg = format!(
            "`{}` doesn't have the signature that the trait `{trait_text}` declares",
            wanted.name
        );
        let label = match generic {
            true => "it has type parameters here".to_string(),
            false => format!("this is `{}`", self.sig_text(&found)),
        };
        let d = Diagnostic::error("E0263", msg).primary(info.span, label);
        let d = match wanted.span {
            Some(span) => d.secondary(span, "declared here"),
            None => d,
        };
        let (found, wanted) = (self.sig_text(&found), self.sig_text(wanted));
        // The program can declare a type with the name of a built-in one.
        let d = match !generic && found == wanted {
            true => d.note(
                "a type of this program has the name of the built-in type that the trait means",
            ),
            false => d,
        };
        self.err(d.hint(format!("the trait has `{wanted}`")));
        false
    }

    /// The signature of a method as it is written, but with names only for
    /// types.
    fn sig_text(&self, w: &Wanted) -> String {
        let mut params: Vec<String> = w.sig.params.iter().map(|&t| self.ty_name(t)).collect();
        if let Some(receiver) = w.receiver {
            params[0] = match receiver {
                ReceiverKind::Value => "self",
                ReceiverKind::Ref => "&self",
                ReceiverKind::RefMut => "&mut self",
            }
            .to_string();
        }
        let ret = match w.sig.ret {
            Ty::UNIT => String::new(),
            ret => format!(" -> {}", self.ty_name(ret)),
        };
        format!("fn {}({}){ret}", w.name, params.join(", "))
    }

    /// Whether every field of the type of `def`, an impl without a method,
    /// has the operation `op` (E0241): the compiler's version applies it to
    /// each of them.
    fn fields_have(&mut self, op: Op, def: &ImplDef) -> bool {
        let (_, adt) = self.t.tcx.adt_of(def.ty).expect("a type of the program");
        let mut fields = vec![];
        if adt.is_enum() {
            for (vi, v) in adt.variants().iter().enumerate() {
                let path = self.t.tcx.variant_path(adt, vi as u32);
                fields.extend(
                    v.fields
                        .iter()
                        .map(|f| (format!("{path}.{}", f.name), f.ty)),
                );
            }
        } else {
            fields.extend(adt.fields().iter().map(|f| (f.name.clone(), f.ty)));
        }
        for (field, ty) in fields {
            if self.arg_fault(ty).is_some() {
                continue;
            }
            let Err(missing) = self.t.tcx.find_impl(op.bound(), ty) else {
                continue;
            };
            let bound = self.t.tcx.bound_name(op.bound());
            let msg = format!(
                "`{}` can't implement `{bound}` without `{}`: the field `{field}` doesn't",
                self.ty_name(def.ty),
                op.method()
            );
            let d = Diagnostic::error("E0241", msg)
                .primary(def.span, format!("`{field}` is a `{}`", self.ty_name(ty)));
            let d = self.missing_note(d, ty, missing);
            let d = self.with_bound_hint(d, ty, op.bound());
            self.err(d.hint(format!("write `{}` yourself", op.method())));
            return false;
        }
        true
    }

    /// The empty impl that gives `ty` the trait of `op`, for hints. `None`
    /// if the program can't write one, or has one already.
    pub(crate) fn empty_impl_text(&self, op: Op, ty: Ty) -> Option<String> {
        let tcx = &self.t.tcx;
        let (_, def) = tcx.adt_of(ty)?;
        if !op.has_default() || !self.is_own_type(ty) || tcx.impl_of(op.bound(), ty).is_some() {
            return None;
        }
        let bound = tcx.bound_name(op.bound());
        let Some((t, _)) = def.generic else {
            return Some(format!("impl {bound} for {} {{}}", def.name));
        };
        let params = tcx.template(t).params.iter().map(|&p| tcx.param(p));
        let names: Vec<&str> = params.clone().map(|p| p.name.as_str()).collect();
        // The fields need the trait, and the type its own bounds.
        let bounded = params.map(|p| {
            let own = p.bounds.iter().filter(|b| **b != op.bound());
            let all = own.map(|b| tcx.bound_name(*b)).chain([bound.clone()]);
            format!("{}: {}", p.name, all.collect::<Vec<_>>().join(" + "))
        });
        Some(format!(
            "impl[{}] {bound} for {}[{}] {{}}",
            bounded.collect::<Vec<_>>().join(", "),
            def.name,
            names.join(", ")
        ))
    }

    /// The impl of `Drop` that `def` and `decl` describe must be for every
    /// instance of its type (E0271). Otherwise a type argument would
    /// decide whether `drop` runs, and generic code couldn't tell.
    fn check_covers_every_instance(&mut self, def: &ImplDef, decl: &ImplDecl) {
        let (_, adt) = self.t.tcx.adt_of(def.ty).expect("a type of the program");
        let Some((template, args)) = adt.generic.clone() else {
            return;
        };
        for (n, arg) in args.into_iter().enumerate() {
            let TyKind::Param(p) = *self.t.tcx.kind(arg) else {
                unreachable!("the type arguments of an impl are parameters");
            };
            let own = self.t.tcx.template(template).params[n];
            let own_ty = self.t.tcx.param_ty(own);
            let bounds = self.t.tcx.param(p).bounds.iter();
            let mut extra = bounds.filter(|&&b| !self.t.tcx.declares(own_ty, b));
            let Some(&extra) = extra.next() else {
                continue;
            };
            let at = def.params.iter().position(|&q| q == p);
            let written = &decl.generics[at.expect("a parameter of the impl")];
            let mut names = written.bounds.iter();
            let name = names.find(|b| self.find_trait(**b) == Some(extra));
            let span = name.expect("a declared bound").span();
            let (param, bound) = (
                self.t.tcx.param(p).name.clone(),
                self.t.tcx.bound_name(extra),
            );
            let of = self.ctor_name(def.ty);
            let msg = format!("an impl of `Drop` must cover every `{of}`");
            let own_span = self.t.tcx.param(own).span;
            self.err(
                Diagnostic::error("E0271", msg)
                    .primary(span, format!("`{of}` doesn't ask for `{param}: {bound}`"))
                    .secondary(own_span, "declared here")
                    .note("whether a value is cleaned up can't depend on its type arguments")
                    .hint("remove the bound here, or add it to the type"),
            );
            return;
        }
    }

    /// `d` with a note about the part of `ty` that is the reason why it
    /// doesn't implement a trait, unless that is `ty` itself. For `Clone`,
    /// it also says why the compiler's version isn't there.
    pub(crate) fn missing_note(&self, d: Diagnostic, ty: Ty, missing: Missing) -> Diagnostic {
        let bound = self.t.tcx.bound_name(missing.bound);
        let (part, name) = (self.ty_name(missing.ty), self.ty_name(ty));
        let d = match missing.ty == ty {
            true => d,
            false => d.note(format!(
                "because `{part}`, a part of `{name}`, doesn't implement `{bound}`"
            )),
        };
        if missing.bound == Bound::Clone && self.t.tcx.has_drop_impl(missing.ty) {
            return d
                .note(format!(
                    "`{part}` implements `Drop`, so it isn't cloned automatically: `drop` would run for the copy too"
                ))
                .hint(format!("write an impl of `Clone` for `{part}` if a copy makes sense"));
        }
        d
    }
}
