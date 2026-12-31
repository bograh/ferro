//! Working out type arguments.
//!
//! The type arguments of a generic call, struct literal or variant are
//! found from the expression itself and the type its context expects;
//! what follows it doesn't count. In order:
//!
//! 1. arguments written in brackets, and those of the receiver's type;
//! 2. the types of the operands (call arguments, fields), left to right,
//!    but not of those whose own type depends on a hint;
//! 3. the expected type;
//! 4. the operands left out in step 2: first those that have a type
//!    without a hint too (`1` is an `int`), then the rest (`None`,
//!    closures and generic functions).
//!
//! Every operand is checked exactly once, with its parameter type as the
//! hint if that is fully known by then. A closure or a generic function
//! gets what is known of it: the `int` in `fn(int) -> U`. A parameter that
//! is still unknown at the end is E0237.

use std::collections::HashMap;

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::generics::{ArgFault, TypeRef};
use crate::{BuiltinEnum, FnId, ParamId, RcFn, Res, Ty, TyKind};

/// The use of a generic item whose type arguments are worked out.
pub(crate) struct Site {
    /// The call, struct literal or variant.
    pub e: ExprId,
    /// The name of the item in it, for errors.
    pub span: Span,
    /// The item, for errors: `` function `f` ``.
    pub what: String,
    /// How to write its type arguments: `f[int](..)`. `None` if they can't
    /// be written.
    pub example: Option<String>,
    pub generics: Vec<ParamId>,
    /// The first of `generics` that belong to the `impl` block.
    pub from_impl: usize,
    /// The type arguments known from the start, for the first of
    /// `generics`.
    pub known: Vec<Ty>,
    /// The operands, with their types as declared.
    pub operands: Vec<(ExprId, Ty)>,
    /// The type of the result, as declared.
    pub ret: Ty,
    /// Whether an error in the operands (a missing one) is reported
    /// already, so an unknown parameter isn't another.
    pub broken: bool,
}

/// A type argument that holds a reference, for E0310.
#[derive(Clone, Copy)]
pub(crate) struct RefArg {
    param: ParamId,
    ty: Ty,
    /// What made it that: an operand, or the name of the item.
    span: Span,
}

/// How much the type of an expression depends on a hint.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Needs {
    /// It has one type: `x`, `f(x)`.
    Nothing,
    /// It has a type without a hint, but takes the hint's: `1`, `Some(1)`.
    Better,
    /// It has no type without a hint: `None`, `vec[]`.
    Hint,
}

impl Checker<'_> {
    /// Checks the operands of `site` and works out its type arguments, one
    /// for each of its parameters. `None` if they can't be known or aren't
    /// allowed: that is reported (for references, by `check_ref_escapes`),
    /// and the expression has no type.
    pub(crate) fn infer(&mut self, site: Site, expected: Option<Ty>) -> Option<Vec<Ty>> {
        let generics = &site.generics;
        let mut map: HashMap<ParamId, Ty> = HashMap::new();
        map.extend(generics.iter().copied().zip(site.known.iter().copied()));
        // The operand that each argument came from.
        let mut from: HashMap<ParamId, Span> = HashMap::new();
        let mut broken = site.broken;
        // Whether an operand never has a value, and so says nothing.
        let mut never = false;
        let mut todo: Vec<(ExprId, Ty, Vec<ParamId>, Needs)> = vec![];
        for &(e, ty) in &site.operands {
            let params = self.params_in(ty);
            let known = params.iter().all(|p| map.contains_key(p));
            let needs = if known { Needs::Nothing } else { self.needs(e) };
            todo.push((e, ty, params, needs));
        }
        if let Some(expected) = expected {
            self.adopt_dyn(&site, expected, &mut map);
        }
        for stage in [Needs::Nothing, Needs::Better, Needs::Hint] {
            if stage == Needs::Better
                && let Some(expected) = expected
            {
                self.infer_from_context(generics, site.ret, expected, &mut map);
            }
            let mut later = vec![];
            for (e, declared, params, needs) in todo {
                let known = params.iter().all(|p| map.contains_key(p));
                if needs > stage && !known {
                    later.push((e, declared, params, needs));
                    continue;
                }
                if known {
                    // A type argument that isn't allowed is reported; what
                    // doesn't fit it isn't.
                    if params
                        .iter()
                        .any(|p| self.arg_fault_of(*p, map[p]).is_some())
                    {
                        self.expr_with(e, Some(Ty::ERROR));
                        broken = true;
                    } else {
                        let param = self.t.tcx.subst(declared, &map);
                        let ty = self.expr_with(e, Some(param));
                        broken |= !self.coerce_arg(e, ty, param);
                    }
                    continue;
                }
                let hint = match self.is_open_fn(e) {
                    _ if broken => Some(Ty::ERROR),
                    true => self.partial_fn(generics, declared, &map),
                    false => None,
                };
                let ty = self.expr_with(e, hint);
                if ty == Ty::NEVER {
                    never = true;
                } else if self.t.tcx.has_error(ty) {
                    broken = true;
                } else if self.match_operand(generics, declared, ty, &mut map) {
                    for p in params {
                        from.entry(p).or_insert(self.span(e));
                    }
                    let param = self.t.tcx.subst(declared, &map);
                    broken |= !self.coerce_arg(e, ty, param);
                } else {
                    let hint = self.borrowed_fn_hint(ty, declared);
                    self.mismatch(ty, declared, self.span(e), hint);
                    broken = true;
                }
            }
            todo = later;
        }
        let mut unknown = vec![];
        for &p in generics {
            if map.contains_key(&p) {
                continue;
            }
            // The operand that would say what it is never has a value, so
            // the code after it never runs. As in Rust, `()` will do.
            let bounds = &self.t.tcx.param(p).bounds;
            let holds = |ty: &Ty| bounds.iter().all(|&b| self.t.tcx.satisfies(*ty, b));
            match [Ty::UNIT, Ty::I64].into_iter().find(holds) {
                Some(ty) if never => {
                    map.insert(p, ty);
                }
                _ => unknown.push(p),
            }
        }
        if !unknown.is_empty() {
            let silent = broken
                || expected == Some(Ty::ERROR)
                || generics.iter().any(|p| self.bad_params.contains(p));
            if !silent {
                self.unknown_params(&site, &unknown);
            }
            return None;
        }
        let args: Vec<Ty> = generics.iter().map(|p| map[p]).collect();
        self.check_type_args(&site, &args, &from).then_some(args)
    }

    /// Whether the type arguments `args`, worked out for `site`, are types
    /// that may be type arguments and satisfy the bounds.
    fn check_type_args(&mut self, site: &Site, args: &[Ty], from: &HashMap<ParamId, Span>) -> bool {
        let mut ok = true;
        for (&param, &ty) in site.generics.iter().zip(args) {
            let span = from.get(&param).copied().unwrap_or(site.span);
            match self.arg_fault_of(param, ty) {
                None => continue,
                Some(ArgFault::Error) => {}
                Some(ArgFault::Ref) => {
                    self.ref_args
                        .entry(site.e)
                        .or_insert(RefArg { param, ty, span });
                }
                Some(ArgFault::Dyn) => {
                    // A value of the type is moved, which is reported.
                    let moved = |(e, _): &(ExprId, Ty)| self.t.tcx.dyn_of(self.t.ty(*e)).is_some();
                    if site.operands.iter().any(moved) {
                        ok = false;
                        continue;
                    }
                    let name = self.t.tcx.param(param).name.clone();
                    let label = format!("this makes `{name}` a `{}`", self.ty_name(ty));
                    self.err(
                        Diagnostic::error("E0269", "a type argument can't be a `dyn` type")
                            .primary(span, label)
                            .note(format!(
                                "generic code may move or store a `{name}`, and the size of a `dyn` value isn't known"
                            ))
                            .hint("take a `&dyn ..` instead of a reference to a type parameter"),
                    );
                }
                Some(ArgFault::Never) => {
                    let label = format!(
                        "this makes `{}` a `{}`",
                        self.t.tcx.param(param).name,
                        self.ty_name(ty)
                    );
                    self.err(
                        Diagnostic::error("E0236", "a type argument can't be or contain `!`")
                            .primary(span, label)
                            .note("`!` is the type of an expression that never has a value"),
                    );
                }
            }
            ok = false;
        }
        let needed_by = |i| {
            if i < site.from_impl {
                format!("the `impl` block of {}", site.what)
            } else {
                site.what.clone()
            }
        };
        self.bounds_hold(&site.generics, args, site.span, needed_by) && ok
    }

    /// E0310 for the type argument `arg`, which holds a reference.
    pub(crate) fn ref_arg_error(&mut self, arg: RefArg) {
        let name = self.t.tcx.param(arg.param).name.clone();
        let label = format!("this makes `{name}` a `{}`", self.ty_name(arg.ty));
        let hint = if self.t.tcx.fn_ty(arg.ty).is_some() {
            "pass an owned function, `fn(..)`, instead"
        } else {
            "pass a value instead, such as a copy made with `.clone()`"
        };
        self.err(
            Diagnostic::error("E0310", "a type argument can't be or contain a reference")
                .primary(arg.span, label)
                .note(format!(
                    "generic code may store a `{name}`, and a reference can't be stored"
                ))
                .hint(hint),
        );
    }

    /// E0237 for the parameters `unknown` of `site`.
    fn unknown_params(&mut self, site: &Site, unknown: &[ParamId]) {
        let names: Vec<String> = unknown
            .iter()
            .map(|p| format!("`{}`", self.t.tcx.param(*p).name))
            .collect();
        let label = match &names[..] {
            [one] => format!("can't tell what {one} is"),
            _ => format!("can't tell what {} are", names.join(" and ")),
        };
        let hint = match &site.example {
            Some(example) => format!("write the type arguments, e.g. `{example}`"),
            None => "give the result a type, e.g. `let x: Vec[int] = ...`".to_string(),
        };
        self.err(
            Diagnostic::error("E0237", "type annotations needed")
                .primary(site.span, label)
                .note("only the arguments and the expected type count, not what comes after")
                .hint(hint),
        );
    }

    /// The function type `declared` with the parameters in `map` replaced
    /// by their types, and the others of `generics` by `Ty::ERROR`: a hint
    /// for an expression that can do with less than a whole type.
    fn partial_fn(
        &mut self,
        generics: &[ParamId],
        declared: Ty,
        map: &HashMap<ParamId, Ty>,
    ) -> Option<Ty> {
        self.t.tcx.fn_ty(declared)?;
        let known = |p| map.get(p).copied().unwrap_or(Ty::ERROR);
        let map = generics.iter().map(|p| (*p, known(p))).collect();
        Some(self.t.tcx.subst(declared, &map))
    }

    /// Whether `e` is a closure, or a generic function without its type
    /// arguments, used as a value: its type depends on what is expected,
    /// and it says itself what it still needs to know.
    fn is_open_fn(&self, e: ExprId) -> bool {
        let id = match &self.m.expr(e).kind {
            ExprKind::Closure(_) => return true,
            ExprKind::Name(sym) => match self.lookup(*sym) {
                Some(Res::Fn(id)) => Some(id),
                Some(Res::Local(_) | Res::Builtin(_)) | None => None,
            },
            ExprKind::Field(base, name) if self.package_name(*base).is_some() => {
                self.package_fn(*base, *name)
            }
            ExprKind::Field(base, name) if self.is_open_trait_fn(*base, name.sym) => {
                return true;
            }
            ExprKind::Field(base, name) => match self.named_type(*base) {
                Some(owner @ TypeRef::Template(_)) => self.methods.get(&(owner, name.sym)).copied(),
                Some(TypeRef::Ty(ty)) => {
                    let id = self.method_of(ty, name.sym);
                    id.filter(|&id| self.fn_own_params(id) > 0)
                }
                None => None,
            },
            _ => None,
        };
        id.is_some_and(|id| !self.t.fn_info(id).generics.is_empty())
    }

    // ----- matching types ------------------------------------------------

    /// The type parameters that `ty` mentions.
    fn params_in(&self, ty: Ty) -> Vec<ParamId> {
        let parts = self.t.tcx.parts_with_params(ty).into_iter();
        parts
            .filter_map(|t| match self.t.tcx.kind(t) {
                TyKind::Param(p) => Some(*p),
                _ => None,
            })
            .collect()
    }

    /// Adds the arguments that follow from the expected type of the
    /// result. That is only a hint: whether the types fit is checked
    /// later, so parts that don't match are ignored, and so are types that
    /// can't be type arguments.
    fn infer_from_context(
        &self,
        generics: &[ParamId],
        ret: Ty,
        expected: Ty,
        map: &mut HashMap<ParamId, Ty>,
    ) {
        if matches!(expected, Ty::ERROR | Ty::NEVER) {
            return;
        }
        let mut found = map.clone();
        self.match_types(generics, ret, expected, &mut found);
        for (p, ty) in found {
            if self.arg_fault_of(p, ty).is_none() {
                map.entry(p).or_insert(ty);
            }
        }
    }

    /// Adds the arguments with a `dyn` type in them that follow from the
    /// expected type of the result. They have to be known before the
    /// operands are checked, because only then a `Box[Circle]` among those
    /// becomes a `Box[dyn Shape]`: afterwards it is part of another value.
    fn adopt_dyn(&self, site: &Site, expected: Ty, map: &mut HashMap<ParamId, Ty>) {
        if !self.mentions_dyn(expected) {
            return;
        }
        let mut found = map.clone();
        self.match_types(&site.generics, site.ret, expected, &mut found);
        for (p, ty) in found {
            // `id(b)` can also convert its result. So its parameter takes
            // the type only if every operand fits it.
            let is_p = |ty: Ty| matches!(self.t.tcx.kind(ty), TyKind::Param(q) if *q == p);
            let fits = || {
                let mut operands = site.operands.iter();
                let bounds = &self.t.tcx.param(p).bounds;
                operands.all(|&(_, ty)| is_p(ty) || !self.params_in(ty).contains(&p))
                    && bounds.iter().all(|&b| self.t.tcx.satisfies(ty, b))
            };
            if self.mentions_dyn(ty)
                && self.arg_fault_of(p, ty).is_none()
                && (!is_p(site.ret) || fits())
            {
                map.entry(p).or_insert(ty);
            }
        }
    }

    /// Matches the type `found` of an operand against its declared type,
    /// through the conversions that `coerce_arg` makes: `&mut A` passes as
    /// `&A`, a reference to a box or an `Rc` as a reference to its
    /// contents, and a reference to a function as a borrowed function. A
    /// box or an `Rc` isn't looked into for a bare parameter: `&Box[P]` for
    /// `&T` makes `T` a `Box[P]`.
    fn match_operand(
        &self,
        generics: &[ParamId],
        declared: Ty,
        found: Ty,
        map: &mut HashMap<ParamId, Ty>,
    ) -> bool {
        let tcx = &self.t.tcx;
        let borrowed = |ty| tcx.fn_ty(ty).is_some_and(|f| f.borrowed);
        let declared = match tcx.pointee(declared) {
            // There is no variable or field behind a borrowed function
            // that a reference could point to.
            Some(_) if borrowed(found) => return false,
            Some((inner, _)) => inner,
            None if borrowed(declared) => declared,
            None => return self.match_types(generics, declared, found, map),
        };
        // For an operand that isn't a reference, this finds the type that
        // the error about the missing `&` shows.
        let mut found = tcx.pointee(found).map_or(found, |(inner, _)| inner);
        loop {
            let mut trial = map.clone();
            if self.match_types(generics, declared, found, &mut trial) {
                *map = trial;
                return true;
            }
            match tcx.box_inner(found).or_else(|| tcx.rc_inner(found)) {
                Some(inner) => found = inner,
                None => return false,
            }
        }
    }

    /// Finds the parameters `generics` in `declared` such that it becomes
    /// `found`, and adds those that aren't in `map` yet. False if the two
    /// have a different structure. Parameters that are known already, or
    /// found twice, aren't compared, and neither is what kind of function
    /// a function is.
    pub(crate) fn match_types(
        &self,
        generics: &[ParamId],
        declared: Ty,
        found: Ty,
        map: &mut HashMap<ParamId, Ty>,
    ) -> bool {
        let tcx = &self.t.tcx;
        if !tcx.has_param(declared) {
            return true;
        }
        let (a, b) = (tcx.kind(declared), tcx.kind(found));
        let same = match a {
            TyKind::Param(p) => {
                if generics.contains(p) {
                    map.entry(*p).or_insert(found);
                }
                return true;
            }
            TyKind::Tuple(a) => matches!(b, TyKind::Tuple(b) if a.len() == b.len()),
            TyKind::Env(a) => matches!(b, TyKind::Env(b) if a.len() == b.len()),
            TyKind::Ref(a, _) => matches!(b, TyKind::Ref(b, _) if a == b),
            TyKind::Box(_) => matches!(b, TyKind::Box(_)),
            TyKind::Vec(_) => matches!(b, TyKind::Vec(_)),
            TyKind::Fn { sig: a, .. } | TyKind::FnRef { sig: a, .. } => match b {
                TyKind::Fn { sig: b, .. } | TyKind::FnRef { sig: b, .. } => a.len() == b.len(),
                _ => false,
            },
            TyKind::Rc(_) => matches!(b, TyKind::Rc(_)),
            TyKind::Task(_) => matches!(b, TyKind::Task(_)),
            TyKind::Mutex(_) => matches!(b, TyKind::Mutex(_)),
            TyKind::Chan(a, _) => matches!(b, TyKind::Chan(b, _) if a == b),
            TyKind::Adt(_) => {
                matches!(b, TyKind::Adt(_)) && self.decl_of(declared) == self.decl_of(found)
            }
            // These hold no parameters.
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::String
            | TyKind::Dyn(_)
            | TyKind::Never
            | TyKind::Error => return true,
        };
        same && tcx
            .parts(a)
            .iter()
            .zip(tcx.parts(b))
            .all(|(a, b)| self.match_types(generics, *a, *b, map))
    }

    // ----- hints ---------------------------------------------------------

    /// How much the type of `e` depends on a hint. Decides only in which
    /// order operands are checked: `e` itself isn't checked yet.
    fn needs(&self, e: ExprId) -> Needs {
        if self.is_open_fn(e) {
            return Needs::Hint;
        }
        match &self.m.expr(e).kind {
            ExprKind::Closure(_) => Needs::Hint,
            ExprKind::Go(a) => self.needs(*a),
            ExprKind::Int(_) | ExprKind::Float(_) => Needs::Better,
            ExprKind::Unary(_, a) | ExprKind::Ref(_, a) => self.needs(*a),
            ExprKind::Binary(op, a, b) => match op {
                BinOp::Eq
                | BinOp::Ne
                | BinOp::Lt
                | BinOp::Le
                | BinOp::Gt
                | BinOp::Ge
                | BinOp::And
                | BinOp::Or => Needs::Nothing,
                BinOp::Shl | BinOp::Shr => self.needs(*a),
                BinOp::Add
                | BinOp::Sub
                | BinOp::Mul
                | BinOp::Div
                | BinOp::Rem
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor => self.needs(*a).min(self.needs(*b)),
            },
            // A name that isn't found can be a variant without fields.
            // Otherwise it is a variable declared inside the operand: the
            // `x` of `match o { Some(x) => x, None => 0 }`.
            ExprKind::Name(sym) => {
                let found = self.lookup(*sym).is_some();
                if !found
                    && (BuiltinEnum::of_variant(*sym).is_some() || self.is_variant_somewhere(*sym))
                {
                    Needs::Hint
                } else {
                    Needs::Nothing
                }
            }
            ExprKind::Tuple(elems) => {
                let needs = elems.iter().map(|e| self.needs(*e));
                needs.max().unwrap_or(Needs::Nothing)
            }
            // The later elements take their hint from the first.
            ExprKind::VecLit(elems) => match elems.first() {
                Some(first) => self.needs(*first),
                None => Needs::Hint,
            },
            ExprKind::Call(callee, args) => {
                let ExprKind::Name(sym) = self.m.expr(*callee).kind else {
                    return Needs::Nothing;
                };
                match (self.lookup(sym), &args[..]) {
                    (Some(Res::Fn(id)), _) => self.fn_needs(id, 0, args),
                    (Some(Res::Local(_) | Res::Builtin(_)), _) => Needs::Nothing,
                    (None, [arg]) if sym == Symbol::SOME => self.needs(*arg),
                    (None, _) => Needs::Hint,
                }
            }
            ExprKind::MethodCall(recv, name, args) => {
                if let Some(id) = self.package_fn(*recv, *name) {
                    return self.fn_needs(id, 0, args);
                }
                if self.is_builtin_name(*recv, "Box") {
                    return args.first().map_or(Needs::Nothing, |a| self.needs(*a));
                }
                if self.is_builtin_name(*recv, "Vec") {
                    return Needs::Hint;
                }
                if self.trait_ref(*recv).is_some() {
                    // `Self` comes from the arguments, or from the hint.
                    return match args.first() {
                        Some(_) => Needs::Nothing,
                        None => Needs::Hint,
                    };
                }
                if self.is_mutex_name(*recv) {
                    return args.first().map_or(Needs::Nothing, |a| self.needs(*a));
                }
                if self.is_rc_name(*recv) {
                    return match RcFn::named(self.name(name.sym)) {
                        Some(RcFn::New | RcFn::TryUnwrap) => {
                            args.first().map_or(Needs::Nothing, |a| self.needs(*a))
                        }
                        Some(RcFn::PtrEq | RcFn::Count) | None => Needs::Nothing,
                    };
                }
                match self.named_type(*recv) {
                    Some(TypeRef::Template(t)) => {
                        if let Some(needs) = self.variant_needs(t, name.sym, args) {
                            return needs;
                        }
                        match self.methods.get(&(TypeRef::Template(t), name.sym)) {
                            Some(&id) => self.fn_needs(id, 0, args),
                            None if self.template_has_trait_fn(t, name.sym) => Needs::Hint,
                            None => Needs::Nothing,
                        }
                    }
                    Some(TypeRef::Ty(ty)) => match self.method_of(ty, name.sym) {
                        Some(id) => {
                            let info = self.t.fn_info(id);
                            let own = self.fn_own_params(id);
                            self.fn_needs(id, info.generics.len() - own, args)
                        }
                        None => Needs::Nothing,
                    },
                    None => Needs::Nothing,
                }
            }
            ExprKind::Field(base, name) => match self.named_type(*base) {
                Some(TypeRef::Template(t)) => self
                    .variant_needs(t, name.sym, &[])
                    .unwrap_or(Needs::Nothing),
                Some(TypeRef::Ty(_)) | None => Needs::Nothing,
            },
            ExprKind::StructLit(name, fields) => match self.named_type(*name) {
                Some(TypeRef::Template(t)) => {
                    let def = self.t.tcx.template(t);
                    let crate::AdtKind::Struct(declared) = &def.kind else {
                        return Needs::Nothing;
                    };
                    let operands = fields.iter().filter_map(|f| {
                        let field = declared.iter().find(|d| d.sym == f.name.sym)?;
                        Some((f.value, field.ty))
                    });
                    self.generic_needs(&def.params, operands)
                }
                Some(TypeRef::Ty(_)) | None => Needs::Nothing,
            },
            ExprKind::Block(b) => self.block_needs(b),
            ExprKind::If(_, then, els) | ExprKind::IfLet(_, _, then, els) => {
                // The other branches take their hint from the first one
                // that has a value.
                match (self.diverges(then.tail), els) {
                    (true, Some(els)) => self.needs(*els),
                    _ => self.block_needs(then),
                }
            }
            ExprKind::Match(_, arms) => arms
                .iter()
                .find(|a| !self.diverges(Some(a.body)))
                .map_or(Needs::Nothing, |a| self.needs(a.body)),
            ExprKind::Select(arms) => arms
                .iter()
                .find(|a| !self.diverges(Some(a.body)))
                .map_or(Needs::Nothing, |a| self.needs(a.body)),
            ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Deref(_)
            | ExprKind::Assign(..)
            | ExprKind::TupleField(..)
            | ExprKind::Try(_)
            | ExprKind::Index(..)
            | ExprKind::TypeArgs(..)
            | ExprKind::Type(_)
            | ExprKind::While(..)
            | ExprKind::WhileLet(..)
            | ExprKind::For(..)
            | ExprKind::Loop(_)
            | ExprKind::Break(_)
            | ExprKind::Continue
            | ExprKind::Return(_)
            | ExprKind::Error => Needs::Nothing,
        }
    }

    fn block_needs(&self, b: &Block) -> Needs {
        b.tail.map_or(Needs::Nothing, |t| self.needs(t))
    }

    /// Whether the block tail or arm body `e` plainly has no value.
    fn diverges(&self, e: Option<ExprId>) -> bool {
        e.is_some_and(|e| {
            matches!(
                self.m.expr(e).kind,
                ExprKind::Return(_) | ExprKind::Break(_) | ExprKind::Continue
            )
        })
    }

    /// How many of its type parameters the function declares itself.
    pub(crate) fn fn_own_params(&self, id: FnId) -> usize {
        self.t.fn_info(id).source.decl(self.m).generics.len()
    }

    /// `needs` for a call of `id` with `args`, where the first `known` type
    /// arguments are given.
    fn fn_needs(&self, id: FnId, known: usize, args: &[ExprId]) -> Needs {
        let info = self.t.fn_info(id);
        if info.receiver.is_some() {
            return Needs::Nothing;
        }
        let in_ret = self.params_in(info.sig.ret);
        let unknown: Vec<ParamId> = info.generics[known..]
            .iter()
            .copied()
            .filter(|p| in_ret.contains(p))
            .collect();
        let operands = args.iter().copied().zip(info.sig.params.iter().copied());
        self.generic_needs(&unknown, operands)
    }

    /// `needs` for the variant `sym` of `t` built from `args`; `None` if
    /// there is none.
    fn variant_needs(&self, t: crate::TemplateId, sym: Symbol, args: &[ExprId]) -> Option<Needs> {
        let def = self.t.tcx.template(t);
        let crate::AdtKind::Enum(variants) = &def.kind else {
            return None;
        };
        let v = variants.iter().find(|v| v.sym == sym)?;
        let fields = v.fields.iter().map(|f| f.ty);
        Some(self.generic_needs(&def.params, args.iter().copied().zip(fields)))
    }

    /// `needs` for a use of a generic item: each of `params` is known as
    /// well as the best operand that mentions it.
    fn generic_needs(
        &self,
        params: &[ParamId],
        operands: impl Iterator<Item = (ExprId, Ty)>,
    ) -> Needs {
        if params.is_empty() {
            return Needs::Nothing;
        }
        let operands: Vec<(Vec<ParamId>, Needs)> = operands
            .map(|(e, ty)| (self.params_in(ty), self.needs(e)))
            .collect();
        let best = |p: &ParamId| {
            let mentions = operands.iter().filter(|(ps, _)| ps.contains(p));
            mentions.map(|(_, n)| *n).min().unwrap_or(Needs::Hint)
        };
        params.iter().map(best).max().unwrap_or(Needs::Nothing)
    }
}
