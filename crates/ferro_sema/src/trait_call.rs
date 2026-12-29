//! Finding the method of a trait, and calls of it: `c.area()`,
//! `Shape.area(&c)`, `Circle.unit()` and `T.unit()`.
//!
//! All of them become calls of the function in the trait, with the type
//! that is `Self` as its type argument. Which function runs is looked up
//! when generic code is specialized (see `TyCtx::trait_fn`), so a call on a
//! type parameter is no special case.
//!
//! A method is looked for in the type of the receiver without references,
//! and then in what each box and `Rc` holds. In each type, its own methods come
//! first. The first type with a match decides, whether or not the bounds of
//! the impl hold.

use std::collections::HashMap;

use ferro_diag::Diagnostic;
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::generics::TypeRef;
use crate::infer::Site;
use crate::{
    Bound, FnId, Home, MethodRes, Missing, Op, ParamId, TemplateId, TraitId, Ty, TyCtor, TyKind,
};

/// A method that a trait gives a type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// The method of a trait of the program with this function.
    User(TraitId, FnId),
    /// The method of a built-in trait.
    Op(Op),
}

/// A call `x.f(args)` or `X.f(args)`.
#[derive(Clone, Copy)]
pub(crate) struct CallSite<'a> {
    pub e: ExprId,
    pub name: Ident,
    pub args: &'a [ExprId],
    pub expected: Option<Ty>,
}

/// A function of a trait, called where `Self` has to be worked out.
struct OpenCall {
    func: FnId,
    what: String,
    /// The type parameters to find: `Self`, or those of a generic type.
    generics: Vec<ParamId>,
    /// What `Self` is, with `generics` in it.
    self_ty: Ty,
}

impl Checker<'_> {
    // ----- lookup --------------------------------------------------------

    /// The function `sym` of the trait `t`.
    fn trait_fn_named(&self, t: TraitId, sym: Symbol) -> Option<FnId> {
        let methods = &self.t.tcx.trait_def(t).methods;
        methods.iter().find(|m| m.name == sym).map(|m| m.func)
    }

    /// Whether `ty` implements `b`, going only by its constructor.
    fn may_have(&self, ty: Ty, b: Bound) -> bool {
        match self.t.tcx.kind(ty) {
            TyKind::Param(_) => self.t.tcx.declares(ty, b),
            TyKind::Dyn(its) => *its == b,
            _ => self.t.tcx.impl_of(b, ty).is_some(),
        }
    }

    /// The functions called `sym` that traits of the program give `ty`,
    /// with a receiver or without. A trait that is private to another
    /// package gives nothing, and neither does one that this package
    /// doesn't import, itself or through others.
    pub(crate) fn user_offers(&self, ty: Ty, sym: Symbol, method: bool) -> Vec<Offer> {
        let found = self.offers_where(ty, sym, method, |home| self.can_use(home));
        for offer in &found {
            if let Offer::User(t, _) = offer {
                let of_trait = self.t.tcx.trait_def(*t).home.package;
                let mut needed = self.imports.for_methods.borrow_mut();
                needed.insert((self.package, of_trait));
            }
        }
        found
    }

    fn offers_where(
        &self,
        ty: Ty,
        sym: Symbol,
        method: bool,
        allowed: impl Fn(Home) -> bool,
    ) -> Vec<Offer> {
        let mut found = vec![];
        for (t, def) in self.t.tcx.traits() {
            if allowed(def.home)
                && let Some(func) = self.trait_fn_named(t, sym)
                && self.t.fn_info(func).receiver.is_some() == method
                && self.may_have(ty, Bound::User(t))
                && self.is_below(def.home.package)
            {
                found.push(Offer::User(t, func));
            }
        }
        found
    }

    /// E0501 for `name` if only a trait that is private to another package
    /// gives `ty` a function with that name. Returns true if so.
    pub(crate) fn is_private_offer(&mut self, ty: Ty, name: Ident) -> bool {
        let hidden = |method| self.offers_where(ty, name.sym, method, |home| !self.can_use(home));
        let found = hidden(true).into_iter().chain(hidden(false)).next();
        let Some(Offer::User(t, func)) = found else {
            return false;
        };
        let what = format!(
            "the trait `{}`, which has `{}`,",
            self.t.tcx.trait_def(t).name,
            self.name(name.sym)
        );
        let home = self.t.tcx.trait_def(t).home;
        let decl = self.t.fn_info(func).span;
        let d = self.private(name.span, &what, home.package, decl);
        self.err(d);
        true
    }

    /// The methods called `sym` that traits give `ty`.
    fn offers(&self, ty: Ty, sym: Symbol) -> Vec<Offer> {
        let mut found = self.user_offers(ty, sym, true);
        let name = self.name(sym);
        let ops = Op::ALL.into_iter().filter(|op| op.method() == name);
        found.extend(ops.filter(|&op| self.op_offered(ty, op)).map(Offer::Op));
        found
    }

    /// Whether `x.op()` works on an `x: ty` that is `Self` for it.
    fn op_offered(&self, ty: Ty, op: Op) -> bool {
        match op {
            // Never called by the program (E0270).
            Op::Drop => false,
            // What is in a type decides whether it can be cloned, but the
            // method is there.
            Op::Clone => match self.t.tcx.kind(ty) {
                TyKind::Param(_) => self.t.tcx.declares(ty, Bound::Clone),
                _ => true,
            },
            Op::Eq | Op::Ord | Op::Hash | Op::Display => {
                // A box or an `Rc` does what its contents do. So look at
                // those, which may have a method of their own with this
                // name.
                self.t.tcx.deref_target(ty).is_none()
                    && (self.may_have(ty, op.bound()) || self.t.tcx.satisfies(ty, op.bound()))
            }
        }
    }

    /// Whether `ty` itself has something called `sym`, which hides the
    /// methods of traits. A field with a function counts: `x.sym()` calls it.
    fn has_own(&mut self, ty: Ty, sym: Symbol) -> bool {
        self.usable_method_of(ty, sym).is_some()
            || self.fn_field(ty, sym).is_some()
            || (self.name(sym) != "clone" && self.method_arity(ty, sym).is_some())
    }

    /// What traits offer for `x.sym()` with `x: ty`, and the type that is
    /// `Self` for it. `None` if a method of the type itself comes first.
    pub(crate) fn find_offers(&mut self, ty: Ty, sym: Symbol) -> Option<(Ty, Vec<Offer>)> {
        let mut ty = ty;
        loop {
            ty = self.t.tcx.strip_refs(ty);
            if self.has_own(ty, sym) {
                return None;
            }
            let found = self.offers(ty, sym);
            if !found.is_empty() {
                return Some((ty, found));
            }
            ty = self.t.tcx.deref_target(ty)?;
        }
    }

    /// Whether some trait gives the generic type `t` an associated function
    /// called `sym`.
    pub(crate) fn template_has_trait_fn(&self, t: TemplateId, sym: Symbol) -> bool {
        self.t.tcx.traits().any(|(id, def)| {
            let ctor = TyCtor::Template(t);
            self.can_use(def.home)
                && self.is_below(def.home.package)
                && self.t.tcx.impl_for(Bound::User(id), ctor).is_some()
                && self
                    .trait_fn_named(id, sym)
                    .is_some_and(|f| self.t.fn_info(f).receiver.is_none())
        })
    }

    // ----- calls ---------------------------------------------------------

    /// `recv.name(args)`, which `offers` say how to do on the type
    /// `self_ty`.
    pub(crate) fn offered_call(
        &mut self,
        site: CallSite<'_>,
        recv: ExprId,
        self_ty: Ty,
        offers: &[Offer],
    ) -> Ty {
        match *offers {
            [Offer::User(t, func)] => self.trait_method_call(site, recv, self_ty, t, func),
            [Offer::Op(op)] => {
                if !self.has_bound(self_ty, op.bound(), site) {
                    return Ty::ERROR;
                }
                let sig = self.t.tcx.op_sig(op, self_ty);
                let what = format!("method `{}`", op.method());
                self.check_call_args(site.e, &what, &sig.params[1..], site.args);
                self.t.method.insert(site.e, MethodRes::Op(op, self_ty));
                sig.ret
            }
            _ => self.ambiguous(site, self_ty, offers, Some("&x")),
        }
    }

    fn trait_method_call(
        &mut self,
        site: CallSite<'_>,
        recv: ExprId,
        self_ty: Ty,
        t: TraitId,
        func: FnId,
    ) -> Ty {
        if self.is_unsupported_fn(func, site) || !self.has_bound(self_ty, Bound::User(t), site) {
            return Ty::ERROR;
        }
        if self.t.fn_info(func).receiver == Some(ReceiverKind::RefMut) {
            self.check_mut_borrow(recv, Some(self_ty));
        }
        let what = format!("method `{}`", self.name(site.name.sym));
        let CallSite {
            e,
            name,
            args,
            expected,
        } = site;
        let ret = self.call_fn(e, func, name.span, what, vec![self_ty], args, expected);
        self.t.method.insert(e, MethodRes::Method(func));
        ret
    }

    /// `Type.name(args)`, where the type `owner` has no function of its own
    /// with that name. `None` if no trait gives it one.
    pub(crate) fn trait_assoc_call(&mut self, site: CallSite<'_>, owner: TypeRef) -> Option<Ty> {
        let ty = self.decl_ty(owner);
        let offers = self.user_offers(ty, site.name.sym, false);
        let (t, func) = match offers[..] {
            [] => return None,
            [Offer::User(t, func)] => (t, func),
            _ => return Some(self.ambiguous(site, ty, &offers, Some(""))),
        };
        if self.is_unsupported_fn(func, site) {
            return Some(Ty::ERROR);
        }
        let method = self.name(site.name.sym);
        let what = format!("function `{}.{method}`", self.decl_name(owner));
        Some(match owner {
            TypeRef::Ty(ty) => {
                if !self.has_bound(ty, Bound::User(t), site) {
                    return Some(Ty::ERROR);
                }
                let CallSite {
                    e,
                    name,
                    args,
                    expected,
                } = site;
                let ret = self.call_fn(e, func, name.span, what, vec![ty], args, expected);
                self.t.method.insert(e, MethodRes::Assoc(func));
                ret
            }
            TypeRef::Template(template) => {
                let generics = self.t.tcx.template(template).params.clone();
                let call = OpenCall {
                    func,
                    what,
                    generics,
                    self_ty: ty,
                };
                self.open_call(site, call, Bound::User(t))
            }
        })
    }

    /// `Trait.name(args)`: the function of the trait `bound`, with the
    /// receiver, if it has one, as the first argument. The arguments and
    /// the expected type tell what `Self` is.
    pub(crate) fn qualified_call(&mut self, site: CallSite<'_>, bound: Bound) -> Ty {
        let method = self.name(site.name.sym).to_string();
        let trait_text = self.t.tcx.bound_name(bound);
        match bound {
            Bound::User(t) => {
                let Some(func) = self.trait_fn_named(t, site.name.sym) else {
                    return self.no_trait_fn(site, bound);
                };
                if self.is_unsupported_fn(func, site) {
                    return Ty::ERROR;
                }
                let self_param = self.t.tcx.trait_def(t).self_param;
                let call = OpenCall {
                    func,
                    what: format!("function `{trait_text}.{method}`"),
                    generics: vec![self_param],
                    self_ty: self.t.tcx.param_ty(self_param),
                };
                self.open_call(site, call, bound)
            }
            Bound::Copy => self.no_trait_fn(site, bound),
            Bound::Clone | Bound::Eq | Bound::Ord | Bound::Hash | Bound::Display | Bound::Drop => {
                let op = bound.op().expect("a trait with a method");
                if op.method() != method {
                    return self.no_trait_fn(site, bound);
                }
                if op == Op::Drop {
                    self.check_args_only(site.args);
                    self.drop_called(site.name);
                    return Ty::ERROR;
                }
                self.qualified_op(site, op)
            }
        }
    }

    /// `Eq.eq(&x, &y)`: the type of the first argument is `Self`.
    fn qualified_op(&mut self, site: CallSite<'_>, op: Op) -> Ty {
        let what = format!(
            "function `{}.{}`",
            self.t.tcx.bound_name(op.bound()),
            op.method()
        );
        // Recorded even after an error, so that `&` in the arguments counts
        // as a call argument (E0310).
        self.t.method.insert(site.e, MethodRes::OpFn(op, Ty::ERROR));
        let Some((&first, rest)) = site.args.split_first() else {
            let sig = self.t.tcx.op_sig(op, Ty::ERROR);
            self.check_call_args(site.e, &what, &sig.params, site.args);
            return Ty::ERROR;
        };
        let found = self.expr(first);
        // `Self` is never a reference.
        let self_ty = match self.t.tcx.strip_refs(found) {
            Ty::ERROR => {
                self.check_args_only(rest);
                return Ty::ERROR;
            }
            // As in `infer`: the call never happens.
            Ty::NEVER => {
                let holds = |ty: &Ty| self.t.tcx.satisfies(*ty, op.bound());
                let mut any = [Ty::UNIT, Ty::I64].into_iter();
                any.find(holds).expect("`int` has every operation")
            }
            ty => ty,
        };
        if !self.has_bound(self_ty, op.bound(), CallSite { args: rest, ..site }) {
            return Ty::ERROR;
        }
        let sig = self.t.tcx.op_sig(op, self_ty);
        self.coerce_arg(first, found, sig.params[0]);
        if sig.params.len() != site.args.len() {
            // Only the message: the arguments are checked here.
            self.check_arg_count(site.e, &what, &sig.params, site.args);
            self.check_args_only(rest);
            return sig.ret;
        }
        for (&a, &param) in rest.iter().zip(&sig.params[1..]) {
            self.expect_arg(a, param);
        }
        self.t.method.insert(site.e, MethodRes::OpFn(op, self_ty));
        sig.ret
    }

    /// Works out what `Self` is for `call`, and checks its arguments.
    fn open_call(&mut self, site: CallSite<'_>, call: OpenCall, bound: Bound) -> Ty {
        // As in `qualified_op`.
        self.t.method.insert(site.e, MethodRes::Assoc(call.func));
        let info = self.t.fn_info(call.func).clone();
        let self_param = info.generics[0];
        let to_self = HashMap::from([(self_param, call.self_ty)]);
        let params: Vec<Ty> = info
            .sig
            .params
            .iter()
            .map(|&p| self.t.tcx.subst(p, &to_self))
            .collect();
        let ret = self.t.tcx.subst(info.sig.ret, &to_self);
        let broken = !self.check_arg_count(site.e, &call.what, &params, site.args);
        let example = match call.self_ty == self.t.tcx.param_ty(self_param) {
            true => Some(format!("int.{}(..)", self.name(site.name.sym))),
            false => None,
        };
        let open = Site {
            e: site.e,
            span: site.name.span,
            what: call.what,
            example: example.filter(|_| info.receiver.is_none()),
            generics: call.generics.clone(),
            from_impl: 0,
            known: vec![],
            operands: site
                .args
                .iter()
                .copied()
                .zip(params.iter().copied())
                .collect(),
            ret,
            broken,
        };
        let found = self.infer(open, site.expected);
        for &extra in site.args.iter().skip(params.len()) {
            self.expr(extra);
        }
        let Some(found) = found else {
            return Ty::ERROR;
        };
        let map: HashMap<ParamId, Ty> = call.generics.into_iter().zip(found).collect();
        let self_ty = self.t.tcx.subst(call.self_ty, &map);
        if !self.has_bound(self_ty, bound, CallSite { args: &[], ..site }) {
            return Ty::ERROR;
        }
        self.t.type_args.insert(site.e, vec![self_ty]);
        self.t.tcx.subst(ret, &map)
    }

    // ----- functions as values -------------------------------------------

    /// `Circle.area`, `T.area` or `Stack.area`, where a trait gives the
    /// type `owner` this function. `None` if none does.
    pub(crate) fn trait_fn_of_type(&mut self, site: CallSite<'_>, owner: TypeRef) -> Option<Ty> {
        let ty = self.decl_ty(owner);
        let mut offers = self.user_offers(ty, site.name.sym, true);
        offers.extend(self.user_offers(ty, site.name.sym, false));
        let (t, func) = match offers[..] {
            [] => return None,
            [Offer::User(t, func)] => (t, func),
            _ => return Some(self.ambiguous(site, ty, &offers, None)),
        };
        let what = format!(
            "function `{}.{}`",
            self.decl_name(owner),
            self.name(site.name.sym)
        );
        let generics = match owner {
            TypeRef::Ty(_) => vec![],
            TypeRef::Template(template) => self.t.tcx.template(template).params.clone(),
        };
        let open = OpenCall {
            func,
            what,
            generics,
            self_ty: ty,
        };
        Some(self.trait_fn_value(site, open, t))
    }

    /// `Shape.area` as a value. What `Self` is follows from the expected
    /// type.
    pub(crate) fn trait_fn_of_trait(&mut self, site: CallSite<'_>, bound: Bound) -> Ty {
        let method = self.name(site.name.sym).to_string();
        let Bound::User(t) = bound else {
            if bound.op().is_none_or(|op| op.method() != method) {
                return self.no_trait_fn(site, bound);
            }
            let trait_text = self.t.tcx.bound_name(bound);
            self.op_as_value(site.name, &trait_text);
            return Ty::ERROR;
        };
        let Some(func) = self.trait_fn_named(t, site.name.sym) else {
            return self.no_trait_fn(site, bound);
        };
        let self_param = self.t.tcx.trait_def(t).self_param;
        let open = OpenCall {
            func,
            what: format!("function `{}.{method}`", self.t.tcx.bound_name(bound)),
            generics: vec![self_param],
            self_ty: self.t.tcx.param_ty(self_param),
        };
        self.trait_fn_value(site, open, t)
    }

    /// The function `open` of the trait `t` as a value.
    fn trait_fn_value(&mut self, site: CallSite<'_>, open: OpenCall, t: TraitId) -> Ty {
        if self.is_unsupported_fn(open.func, site) {
            return Ty::ERROR;
        }
        let info = self.t.fn_info(open.func).clone();
        let mut sig = info.sig.params;
        sig.push(info.sig.ret);
        // Its declaration is wrong, and reported.
        if sig.contains(&Ty::ERROR) {
            return Ty::ERROR;
        }
        let to_self = HashMap::from([(info.generics[0], open.self_ty)]);
        let ty = TyKind::Fn {
            mutable: false,
            sig,
        };
        let ty = self.t.tcx.intern(ty);
        let mut ty = self.t.tcx.subst(ty, &to_self);
        let mut self_ty = open.self_ty;
        if !open.generics.is_empty() {
            let of_trait = open.self_ty == self.t.tcx.param_ty(info.generics[0]);
            let example = of_trait.then(|| self.implementor(t)).flatten();
            let method = self.name(site.name.sym);
            let infer = Site {
                e: site.e,
                span: site.name.span,
                what: open.what,
                example: example.map(|ty| format!("{ty}.{method}")),
                generics: open.generics.clone(),
                from_impl: 0,
                known: vec![],
                operands: vec![],
                ret: ty,
                broken: false,
            };
            let Some(found) = self.infer(infer, site.expected) else {
                return Ty::ERROR;
            };
            let map = open.generics.into_iter().zip(found).collect();
            ty = self.t.tcx.subst(ty, &map);
            self_ty = self.t.tcx.subst(self_ty, &map);
        }
        if !self.has_bound(self_ty, Bound::User(t), site)
            || self.needs_size(self_ty, site.name.span, crate::dyn_::METHOD_VALUE)
        {
            return Ty::ERROR;
        }
        self.t.type_args.insert(site.e, vec![self_ty]);
        self.t.fn_values.insert(site.e, open.func);
        match site.expected {
            Some(expected) if self.same_sig(ty, expected) => expected,
            _ => ty,
        }
    }

    /// The name of a type that implements the trait `t`, for examples.
    fn implementor(&self, t: TraitId) -> Option<String> {
        let mut impls = self.t.tcx.impls().iter();
        let imp = impls.find(|i| i.bound == Bound::User(t) && i.params.is_empty())?;
        Some(self.ty_name(imp.ty))
    }

    /// Whether `base.sym` is a function of a trait whose `Self` depends on
    /// what is expected: `Shape.area`, or `Stack.area` for a generic type.
    pub(crate) fn is_open_trait_fn(&self, base: ExprId, sym: Symbol) -> bool {
        match (self.named_type(base), self.trait_ref(base)) {
            (Some(TypeRef::Template(t)), _) => self.t.tcx.traits().any(|(id, _)| {
                let imp = self.t.tcx.impl_for(Bound::User(id), TyCtor::Template(t));
                imp.is_some() && self.trait_fn_named(id, sym).is_some()
            }),
            (None, Some(Bound::User(t))) => self.trait_fn_named(t, sym).is_some(),
            _ => false,
        }
    }

    /// Whether `sym` is the method of a built-in trait that `ty` has.
    pub(crate) fn is_op_of(&self, ty: Ty, sym: Symbol) -> bool {
        let name = self.name(sym);
        let mut ops = Op::ALL.into_iter().filter(|op| op.method() == name);
        ops.any(|op| self.op_offered(ty, op))
    }

    /// E0207 for the method `name` of a built-in trait, used as a value.
    pub(crate) fn op_as_value(&mut self, name: Ident, owner: &str) {
        let method = self.name(name.sym);
        let msg = format!("`{owner}.{method}` is built in and cannot be used as a value");
        self.err(
            Diagnostic::error("E0207", msg)
                .primary(name.span, "")
                .hint("call it in a closure, `fn(x) => ...`"),
        );
    }

    // ----- errors --------------------------------------------------------

    /// Whether `ty` implements `b`, which the call `site` needs. If not,
    /// that is E0241, and the arguments are checked for errors of their
    /// own.
    fn has_bound(&mut self, ty: Ty, b: Bound, site: CallSite<'_>) -> bool {
        let Err(missing) = self.t.tcx.find_impl(b, ty) else {
            return true;
        };
        self.check_args_only(site.args);
        self.not_implemented(ty, b, missing, site.name);
        false
    }

    /// E0241 for the method `method` of the trait `b`, called on a `ty`
    /// that doesn't implement it because of `missing`.
    pub(crate) fn not_implemented(&mut self, ty: Ty, b: Bound, missing: Missing, method: Ident) {
        let (name, bound) = (self.ty_name(ty), self.t.tcx.bound_name(b));
        let d = Diagnostic::error("E0241", format!("`{name}` doesn't implement `{bound}`"))
            .primary(method.span, format!("this needs `{bound}`"));
        let d = self.missing_note(d, ty, missing);
        let d = self.with_bound_hint(d, ty, b);
        self.err(d);
    }

    /// Whether the function `func` of a trait has type parameters. That
    /// isn't supported, and reported by the parser.
    fn is_unsupported_fn(&mut self, func: FnId, site: CallSite<'_>) -> bool {
        let generic = self.fn_own_params(func) > 0;
        if generic {
            self.check_args_only(site.args);
        }
        generic
    }

    /// E0267: several traits offer the function. `receiver` is how the
    /// value is written as an argument, or empty if there is none, and
    /// `None` if the function isn't called.
    fn ambiguous(
        &mut self,
        site: CallSite<'_>,
        ty: Ty,
        offers: &[Offer],
        receiver: Option<&str>,
    ) -> Ty {
        self.check_args_only(site.args);
        let method = self.name(site.name.sym).to_string();
        let msg = format!(
            "`{}` has more than one `{method}`, from different traits",
            self.ty_name(ty)
        );
        let mut d = Diagnostic::error("E0267", msg)
            .primary(site.name.span, "it isn't clear which one is meant");
        let mut calls = vec![];
        for offer in offers {
            let (bound, span) = match *offer {
                Offer::User(t, func) => (Bound::User(t), Some(self.t.fn_info(func).span)),
                Offer::Op(op) => (op.bound(), None),
            };
            let bound = self.t.tcx.bound_name(bound);
            if let Some(span) = span {
                d = d.secondary(span, format!("the one of `{bound}`"));
            }
            let args = match (receiver, site.args) {
                (None, _) => String::new(),
                (Some(receiver), []) => format!("({receiver})"),
                (Some(""), _) => "(..)".to_string(),
                (Some(receiver), _) => format!("({receiver}, ..)"),
            };
            calls.push(format!("`{bound}.{method}{args}`"));
        }
        self.err(d.hint(format!("name the trait: {}", calls.join(" or "))));
        Ty::ERROR
    }

    /// E0225 for `Trait.name`, which doesn't exist.
    fn no_trait_fn(&mut self, site: CallSite<'_>, bound: Bound) -> Ty {
        self.check_args_only(site.args);
        if matches!(bound, Bound::User(t) if self.is_incomplete(t)) {
            return Ty::ERROR;
        }
        let msg = format!(
            "the trait `{}` has no function `{}`",
            self.t.tcx.bound_name(bound),
            self.name(site.name.sym)
        );
        let d = Diagnostic::error("E0225", msg).primary(site.name.span, "not found");
        let names: Vec<&str> = match bound {
            Bound::User(t) => {
                let methods = self.t.tcx.trait_def(t).methods.iter();
                methods.map(|m| self.name(m.name)).collect()
            }
            _ => bound.op().map(Op::method).into_iter().collect(),
        };
        self.err(self.similar_name_hint(d, site.name.sym, names));
        Ty::ERROR
    }

    /// E0270 for a call of `Drop.drop`.
    pub(crate) fn drop_called(&mut self, name: Ident) {
        self.err(
            Diagnostic::error("E0270", "`drop` can't be called directly")
                .primary(name.span, "runs by itself when the value goes away")
                .hint("to drop a value early, move it into a function: `fn done[T](x: T) {}`"),
        );
    }

    /// `d`, about a function `sym` that `ty` doesn't have, with a hint if a
    /// trait has one. `Err` if there is none.
    pub(crate) fn trait_hint(
        &self,
        d: Diagnostic,
        ty: Ty,
        sym: Symbol,
    ) -> Result<Diagnostic, Diagnostic> {
        if ty == Ty::NEVER {
            return Err(d);
        }
        let mut traits = self.own_traits().into_iter();
        let user = traits.find(|t| self.trait_fn_named(*t, sym).is_some());
        let bound = match user {
            Some(t) => Bound::User(t),
            None if self.name(sym) == Op::Display.method() => Bound::Display,
            None => {
                let name = self.name(sym);
                let mut ops = [Op::Eq, Op::Ord, Op::Hash].into_iter();
                let Some(op) = ops.find(|op| op.method() == name) else {
                    return Err(d);
                };
                let (name, bound) = (self.ty_name(ty), self.t.tcx.bound_name(op.bound()));
                let d = d.note(format!("`{name}` doesn't implement `{bound}`"));
                return Ok(self.without_op(d, ty, op.bound()));
            }
        };
        if bound == Bound::Display {
            let d = match self.t.tcx.find_impl(bound, ty) {
                Err(missing) => self.missing_note(d, ty, missing),
                Ok(_) => d,
            };
            return Ok(self.with_bound_hint(d, ty, bound));
        }
        let (name, bound) = (self.ty_name(ty), self.t.tcx.bound_name(bound));
        let d = match self.t.tcx.kind(ty) {
            TyKind::Param(p) if self.t.tcx.is_self_param(*p) => d,
            TyKind::Param(_) => d.hint(format!("add a bound: `{name}: {bound}`")),
            _ => d.hint(format!(
                "the trait `{bound}` has it, but `{name}` doesn't implement `{bound}`"
            )),
        };
        Ok(d)
    }
}
