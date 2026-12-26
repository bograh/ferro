//! Method calls: `x.m(args)`, and the calls that are written like them:
//! associated functions (`Point.new()`, `Box.new(x)`) and the functions
//! of `std` (`std.mem.swap(&mut a, &mut b)`). The methods of the built-in
//! types are in `string`, `vec`, `option` and `rc`.

use ferro_diag::Diagnostic;
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::expr::PlaceMut;
use crate::generics::TypeRef;
use crate::{Bound, MethodRes, Ty, TyKind};

/// The functions of `std`, for hints.
const STD_FNS: &str = "call its functions by their full path: `std.mem.swap(&mut a, &mut b)`, `std.mem.replace(&mut place, value)`";

/// The functions of `std.mem`, for hints.
const STD_MEM_FNS: &str =
    "`swap(&mut a, &mut b)`, `replace(&mut place, value)` and `take(&mut place)`";

/// The types `std.mem.take` works on (see `TyCtx::has_empty_value`), for
/// hints.
const TAKE_TYPES: &str = "on a `String`, leaving `\"\"` behind, on a `Vec`, leaving an empty vector, and on an `Option`, leaving `None`";

impl Checker<'_> {
    pub(crate) fn method_call(
        &mut self,
        e: ExprId,
        recv: ExprId,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        if let Some(module) = self.std_module(recv) {
            return self.std_call(e, recv, module, name, args, expected);
        }
        if self.is_builtin_name(recv, "Box") {
            self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
            return self.box_call(e, name, args, expected);
        }
        if self.is_builtin_name(recv, "String") {
            self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
            return self.string_assoc_call(e, name, args);
        }
        if self.is_builtin_name(recv, "Vec") {
            self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
            return self.vec_assoc_call(e, name, args, expected);
        }
        if self.is_rc_name(recv) {
            self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
            return self.rc_call(e, name, args, None, expected);
        }
        if let Some(owner) = self.type_ref(recv) {
            self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
            return self.type_call(e, owner, name, args, expected);
        }
        let recv_ty = self.expr(recv);
        let self_ty = self.t.tcx.auto_deref(recv_ty);
        if self_ty == Ty::ERROR || self.is_lost_method(self_ty, name.sym) {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        let method = self.name(name.sym).to_string();
        // A box is cloned as a whole, with its contents, as in Rust. The
        // clone of an `Rc` is another handle.
        let clone_ty = self.t.tcx.strip_refs(recv_ty);
        let clones_owner = method == "clone" && self.is_opaque_owner(clone_ty);
        if !clones_owner && let Some(id) = self.method_of(self_ty, name.sym) {
            let Some(receiver) = self.t.fn_info(id).receiver else {
                self.check_args_only(args);
                let msg = format!("`{method}` is an associated function, not a method");
                let hint = format!("call it as `{}.{method}(...)`", self.ty_name(self_ty));
                self.err(
                    Diagnostic::error("E0232", msg)
                        .primary(name.span, "")
                        .hint(hint),
                );
                return Ty::ERROR;
            };
            if receiver == ReceiverKind::RefMut {
                self.check_mut_borrow(recv, true);
            }
            let what = format!("method `{method}`");
            let known = self.type_args_of(self_ty);
            let ret = self.call_fn(e, id, name.span, what, known, args, expected);
            self.t.method.insert(e, MethodRes::Method(id));
            return ret;
        }
        if method == "clone" {
            self.check_call_args(e, "method `clone`", &[], args);
            if !self.can_clone(clone_ty, name) {
                return Ty::ERROR;
            }
            self.t.method.insert(e, MethodRes::Clone);
            return clone_ty;
        }
        if self.rc_fn_as_method(recv, name, args) {
            return Ty::ERROR;
        }
        if let Some(target) = method
            .strip_prefix("as_")
            .and_then(crate::check::primitive_type)
        {
            self.check_call_args(e, &format!("method `{method}`"), &[], args);
            if !self.can_convert(recv_ty, target) {
                let msg = format!(
                    "cannot convert `{}` to `{}`",
                    self.ty_name(recv_ty),
                    self.ty_name(target)
                );
                self.err(Diagnostic::error("E0226", msg).primary(name.span, ""));
                return Ty::ERROR;
            }
            self.t.method.insert(e, MethodRes::Cast(target));
            return target;
        }
        if let Some(which) = self.t.tcx.builtin_enum_of(self_ty) {
            return self.builtin_enum_method(e, self_ty, which, name, args);
        }
        if self_ty == Ty::STRING {
            return self.string_method(e, recv, name, args);
        }
        if self.t.tcx.vec_elem(self_ty).is_some() {
            return self.vec_method(e, recv, self_ty, name, args);
        }
        self.check_args_only(args);
        let msg = format!(
            "no method named `{method}` found for type `{}`",
            self.ty_name(recv_ty)
        );
        let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
        self.err(self.similar_name_hint(d, name.sym, self.user_method_names(self_ty, true)));
        Ty::ERROR
    }

    /// Whether a `ty` can be copied with `.clone()`, called at `name`
    /// (E0225 if not): a `T` only if it has the bound.
    fn can_clone(&mut self, ty: Ty, name: Ident) -> bool {
        if self.t.tcx.satisfies(ty, Bound::Clone) {
            return true;
        }
        let msg = format!(
            "no method named `clone` found for type `{}`",
            self.ty_name(ty)
        );
        let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
        let d = match self.t.tcx.kind(ty) {
            TyKind::Param(_) => d,
            _ => d.note("cloning a value clones everything in it"),
        };
        let d = self.with_bound_hint(d, ty, Bound::Clone);
        self.err(d);
        false
    }

    /// The type arguments that the type `ty` is written with, if it is an
    /// instance of a generic type.
    pub(crate) fn type_args_of(&self, ty: Ty) -> Vec<Ty> {
        let def = self.t.tcx.adt_of(ty).map(|(_, def)| def);
        match def.and_then(|def| def.generic.as_ref()) {
            Some((_, args)) => args.clone(),
            None => vec![],
        }
    }

    /// `Type.name(args)`: an associated function, or a variant.
    fn type_call(
        &mut self,
        e: ExprId,
        owner: TypeRef,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        if owner == TypeRef::Ty(Ty::ERROR) {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        let ty = self.decl_ty(owner);
        if self.is_lost_method(ty, name.sym) {
            self.check_args_only(args);
            return Ty::ERROR;
        }
        if self.t.tcx.vec_elem(ty).is_some() {
            return self.vec_assoc_call(e, name, args, Some(ty));
        }
        if let Some(inner) = self.t.tcx.box_inner(ty) {
            return self.box_type_call(e, inner, name, args);
        }
        if self.t.tcx.rc_inner(ty).is_some() {
            return self.rc_call(e, name, args, Some(ty), expected);
        }
        // On an enum, a name that isn't an associated function is a
        // variant (and E0234 if it doesn't exist either).
        if let Some((_, def)) = self.t.tcx.adt_of(ty)
            && (def.variant_index(name.sym).is_some()
                || (def.is_enum() && self.method_of(ty, name.sym).is_none()))
        {
            return self.qualified_variant(e, owner, name, Some(args), expected);
        }
        self.assoc_call(e, owner, name, args, expected)
    }

    /// `Box[inner].name(args)`. Like `Box.name(args)`, but the argument
    /// must have the type that `inner` says.
    fn box_type_call(&mut self, e: ExprId, inner: Ty, name: Ident, args: &[ExprId]) -> Ty {
        let boxed = self.t.tcx.intern(TyKind::Box(inner));
        let (arg_ty, ret) = match self.name(name.sym) {
            "into_inner" => (boxed, inner),
            _ => (inner, boxed),
        };
        let found = self.box_call(e, name, args, Some(ret));
        if !matches!(found, Ty::ERROR | Ty::NEVER) && found != ret {
            self.coerce_expr(args[0], self.t.ty(args[0]), arg_ty);
            return ret;
        }
        found
    }

    /// True if `e` is the name of the built-in type `name` (and not a
    /// variable called that): the `Box` of `Box.new(x)`.
    pub(crate) fn is_builtin_name(&self, e: ExprId, name: &str) -> bool {
        let ExprKind::Name(sym) = self.m.expr(e).kind else {
            return false;
        };
        self.name(sym) == name && !self.is_local(sym)
    }

    /// `Box.new(x)` or `Box.into_inner(b)`. The expected type flows into
    /// the argument: `let b: Box[u8] = Box.new(1)` boxes a `u8`.
    fn box_call(&mut self, e: ExprId, name: Ident, args: &[ExprId], expected: Option<Ty>) -> Ty {
        let method = self.name(name.sym).to_string();
        let (res, hint) = match method.as_str() {
            "new" => (
                MethodRes::BoxNew,
                expected.and_then(|t| self.t.tcx.box_inner(t)),
            ),
            "into_inner" => (
                MethodRes::BoxInner,
                expected
                    .filter(|t| !matches!(*t, Ty::ERROR | Ty::NEVER))
                    .map(|t| self.t.tcx.intern(TyKind::Box(t))),
            ),
            _ => {
                self.check_args_only(args);
                let msg = format!("no associated function named `{method}` found for type `Box`");
                self.err(
                    Diagnostic::error("E0225", msg)
                        .primary(name.span, "not found")
                        .hint("`Box` has `Box.new(value)` and `Box.into_inner(box)`"),
                );
                return Ty::ERROR;
            }
        };
        if args.len() != 1 {
            self.check_args_only(args);
            let msg = format!(
                "function `Box.{method}` takes 1 argument(s) but {} were supplied",
                args.len()
            );
            let span = self.span(e);
            self.err(Diagnostic::error("E0203", msg).primary(span, ""));
            return Ty::ERROR;
        }
        let ty = self.expr_with(args[0], hint);
        if ty == Ty::ERROR {
            return Ty::ERROR;
        }
        self.t.method.insert(e, res);
        match res {
            // `Box.new(return 3)`: no box is made.
            MethodRes::BoxNew if ty == Ty::NEVER => Ty::NEVER,
            MethodRes::BoxNew => self.t.tcx.intern(TyKind::Box(ty)),
            _ => match self.t.tcx.box_inner(ty) {
                Some(inner) => inner,
                None if ty == Ty::NEVER => Ty::NEVER,
                None => {
                    self.t.method.remove(&e);
                    let span = self.span(args[0]);
                    let msg = format!("expected `Box[_]`, found `{}`", self.ty_name(ty));
                    self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
                    Ty::ERROR
                }
            },
        }
    }

    /// If `e` is `std.m` (and `std` isn't a variable), the module name
    /// `m`. `std` isn't a value: its functions are only called by their
    /// full path, `std.mem.swap(...)`.
    fn std_module(&self, e: ExprId) -> Option<Ident> {
        let ExprKind::Field(base, module) = self.m.expr(e).kind else {
            return None;
        };
        let ExprKind::Name(sym) = self.m.expr(base).kind else {
            return None;
        };
        let is_std = self.name(sym) == "std" && self.lookup(sym).is_none();
        is_std.then_some(module)
    }

    /// Adds a hint about how `std` is used when an unknown name is `std`.
    pub(crate) fn std_hint(&self, d: Diagnostic, sym: Symbol) -> Diagnostic {
        if self.name(sym) == "std" {
            d.hint(format!("`std` can't be used on its own; {STD_FNS}"))
        } else {
            d
        }
    }

    /// `std.module.name(args)`. Only `std.mem` exists.
    fn std_call(
        &mut self,
        e: ExprId,
        recv: ExprId,
        module: Ident,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
        if let ExprKind::Field(base, _) = self.m.expr(recv).kind {
            self.t.expr_ty[base.0 as usize] = Ty::UNIT;
        }
        if self.name(module.sym) != "mem" {
            self.check_args_only(args);
            let msg = format!("cannot find module `std.{}`", self.name(module.sym));
            self.err(
                Diagnostic::error("E0201", msg)
                    .primary(module.span, "not found in `std`")
                    .hint(format!(
                        "the only module of `std` so far is `std.mem`; {STD_FNS}"
                    )),
            );
            return Ty::ERROR;
        }
        self.mem_call(e, name, args, expected)
    }

    /// `std.mem.swap(&mut a, &mut b)`, `std.mem.replace(&mut a, v)` or
    /// `std.mem.take(&mut a)`. The value type `T` comes from the first
    /// argument, which must be a `&mut T`; the second is a `&mut T` for
    /// `swap` and a `T` for `replace`. `replace` and `take` return a `T`;
    /// `take` needs a `T` with an empty value to leave behind (E0240).
    fn mem_call(&mut self, e: ExprId, name: Ident, args: &[ExprId], expected: Option<Ty>) -> Ty {
        let method = self.name(name.sym).to_string();
        let (res, arity) = match method.as_str() {
            "swap" => (MethodRes::MemSwap, 2),
            "replace" => (MethodRes::MemReplace, 2),
            "take" => (MethodRes::MemTake, 1),
            _ => {
                self.check_args_only(args);
                let msg = format!("cannot find function `std.mem.{method}`");
                self.err(
                    Diagnostic::error("E0225", msg)
                        .primary(name.span, "not found in `std.mem`")
                        .hint(format!("`std.mem` has {STD_MEM_FNS}")),
                );
                return Ty::ERROR;
            }
        };
        // Recorded even if the arguments are wrong, so that `&mut` in them
        // counts as a call argument (E0310).
        self.t.method.insert(e, res);
        let result = |value: Ty| {
            if res == MethodRes::MemSwap {
                Ty::UNIT
            } else {
                value
            }
        };
        if args.len() != arity {
            self.check_args_only(args);
            let msg = format!(
                "function `std.mem.{method}` takes {arity} argument(s) but {} were supplied",
                args.len()
            );
            let span = self.span(e);
            self.err(Diagnostic::error("E0203", msg).primary(span, ""));
            return result(Ty::ERROR);
        }
        // `std.mem.replace(&mut x, 1)` where a `u8` is expected: `x` is one.
        let hint = expected
            .filter(|t| res != MethodRes::MemSwap && !matches!(*t, Ty::ERROR | Ty::NEVER))
            .map(|t| self.t.tcx.intern(TyKind::Ref(true, t)));
        let first = self.expr_with(args[0], hint);
        let value_ty = match self.t.tcx.pointee(first) {
            Some((t, true)) => t,
            _ if matches!(first, Ty::ERROR | Ty::NEVER) => Ty::ERROR,
            found => {
                let span = self.span(args[0]);
                let wanted = match found {
                    Some((t, false)) => format!("&mut {}", self.ty_name(t)),
                    _ => "&mut _".to_string(),
                };
                let msg = format!("expected `{wanted}`, found `{}`", self.ty_name(first));
                self.err(
                    Diagnostic::error("E0202", "mismatched types")
                        .primary(span, msg)
                        .hint(format!(
                            "`std.mem.{method}` changes the value, so it needs a mutable borrow: `&mut x`"
                        )),
                );
                Ty::ERROR
            }
        };
        if value_ty == Ty::ERROR {
            self.check_args_only(&args[1..]);
            // `std.mem.replace(return 3, x)`: the call never happens.
            return result(if first == Ty::NEVER {
                Ty::NEVER
            } else {
                Ty::ERROR
            });
        }
        match res {
            MethodRes::MemSwap => {
                let param = self.t.tcx.intern(TyKind::Ref(true, value_ty));
                self.expect_arg(args[1], param);
            }
            MethodRes::MemReplace => {
                self.expect(args[1], value_ty);
            }
            _ if !self.t.tcx.has_empty_value(value_ty) => {
                let msg = format!(
                    "`std.mem.take` can't be used on a `{}`, which has no empty value",
                    self.ty_name(value_ty)
                );
                let span = self.span(args[0]);
                self.err(
                    Diagnostic::error("E0240", msg)
                        .primary(span, format!("this borrows a `{}`", self.ty_name(value_ty)))
                        .note(format!("`std.mem.take` works {TAKE_TYPES}"))
                        .hint("put a value of your choice in its place with `std.mem.replace(&mut place, new_value)`"),
                );
            }
            _ => {}
        }
        result(value_ty)
    }

    /// `Type.f(args)`: an associated function call.
    fn assoc_call(
        &mut self,
        e: ExprId,
        owner: TypeRef,
        name: Ident,
        args: &[ExprId],
        expected: Option<Ty>,
    ) -> Ty {
        let method = self.name(name.sym).to_string();
        let ty = self.decl_ty(owner);
        let owner_name = self.decl_name(owner);
        let Some(id) = self.method_of(ty, name.sym) else {
            self.check_args_only(args);
            let msg =
                format!("no associated function named `{method}` found for type `{owner_name}`");
            let d = Diagnostic::error("E0225", msg).primary(name.span, "not found");
            self.err(self.similar_name_hint(d, name.sym, self.user_method_names(ty, false)));
            return Ty::ERROR;
        };
        if self.t.fn_info(id).receiver.is_some() {
            self.check_args_only(args);
            let msg = format!("`{method}` is a method, not an associated function");
            self.err(
                Diagnostic::error("E0232", msg)
                    .primary(name.span, "")
                    .hint(format!("call it on a value: `x.{method}(...)`")),
            );
            return Ty::ERROR;
        }
        let what = format!("function `{owner_name}.{method}`");
        let known = match owner {
            TypeRef::Ty(ty) => self.type_args_of(ty),
            TypeRef::Template(_) => vec![],
        };
        let ret = self.call_fn(e, id, name.span, what, known, args, expected);
        self.t.method.insert(e, MethodRes::Assoc(id));
        ret
    }

    /// `&mut e`, and the receiver of a `&mut self` method, need a place
    /// that may be mutated (E0302). A receiver that is a reference is
    /// reborrowed (`r.bump()` borrows `*r`), so only the references
    /// matter. Values that aren't places (temporaries) may always be
    /// borrowed.
    pub(crate) fn check_mut_borrow(&mut self, recv: ExprId, is_receiver: bool) {
        let span = self.span(recv);
        let recv_ty = self.t.ty(recv);
        if is_receiver && let Some(mutable) = self.t.tcx.deref_mutability(recv_ty) {
            // `(*q).shift()` with `q: &&mut Point` reborrows `**q`, which
            // is behind the outer `&`.
            if !mutable || self.behind_shared(recv) {
                let why = self.read_only(recv, true);
                let msg = format!(
                    "cannot borrow `*{}` as mutable, as it is {}",
                    self.place_text(recv),
                    why.place
                );
                self.err(
                    Diagnostic::error("E0302", msg)
                        .primary(span, why.place)
                        .hint(why.hint),
                );
            }
            return;
        }
        match self.place_mutability(recv) {
            PlaceMut::Local(l) if !self.t.local(l).mutable => {
                let info = self.t.local(l).clone();
                let text = self.place_text(recv);
                let msg =
                    format!("cannot borrow `{text}` as mutable, as it is not declared as mutable");
                // `&mut r` with `r: &mut T`: `r` itself is what's wanted.
                let hint = if self.t.tcx.pointee(recv_ty).is_some_and(|(_, m)| m) {
                    format!(
                        "`{text}` is already a `&mut` reference; use `{text}` itself instead of `&mut {text}`"
                    )
                } else {
                    self.immutable_hint(l)
                };
                self.err(
                    Diagnostic::error("E0302", msg)
                        .primary(span, "cannot borrow as mutable")
                        .secondary(info.span, "declared here")
                        .hint(hint),
                );
            }
            PlaceMut::BehindRef(false) => {
                let why = self.read_only(recv, false);
                let msg = format!(
                    "cannot borrow `{}` as mutable, as it is {}",
                    self.place_text(recv),
                    why.place
                );
                self.err(
                    Diagnostic::error("E0302", msg)
                        .primary(span, why.place)
                        .hint(why.hint),
                );
            }
            // Temporaries, `var`s and places behind `&mut` are fine.
            _ => {}
        }
    }

    /// The conversions `x.as_T()` allows (the same set as Rust's `as`
    /// between primitive types).
    pub(crate) fn can_convert(&self, from: Ty, to: Ty) -> bool {
        let numeric = |k: &TyKind| matches!(k, TyKind::Int(_) | TyKind::Float(_));
        match (self.t.tcx.kind(from), self.t.tcx.kind(to)) {
            (TyKind::Never, _) => true,
            (f, t) if numeric(f) && numeric(t) => true,
            (TyKind::Bool | TyKind::Char, TyKind::Int(_)) => true,
            (_, TyKind::Char) => from == Ty::U8 || from == Ty::CHAR,
            (TyKind::Bool, TyKind::Bool) => true,
            _ => false,
        }
    }
}
