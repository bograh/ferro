//! `dyn Trait`: where it may be written, which traits it takes, and the
//! conversions to it.
//!
//! The size of a value behind a `dyn` type isn't known, so the type is only
//! ever the direct contents of a box, an `Rc` or a reference. Each of those
//! is a pointer with a table of what the type can do. A conversion keeps the
//! pointer and adds the table, so it can't reach into a vector or another
//! box.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::packages::PathKind;
use crate::{Bound, TraitId, Ty, TyKind};

/// Why a `Box[dyn T]` can't be cloned, and what to do instead.
pub(crate) const NO_DYN_CLONE: &str = "share the value with an `Rc[dyn ..]`, or give the trait a method that returns a new `Box[dyn ..]`";

/// A method of a trait used as a value, for `needs_size`.
pub(crate) const METHOD_VALUE: &str = "a method used as a function";

impl Checker<'_> {
    // ----- types ---------------------------------------------------------

    /// `resolve_type` for what a box, an `Rc` or a reference holds directly:
    /// the one place where a `dyn` type may be.
    pub(crate) fn resolve_pointee(&mut self, t: &TypeExpr) -> Ty {
        match t.kind {
            TypeExprKind::Dyn(name) => self.resolve_dyn(name),
            _ => self.resolve_type(t),
        }
    }

    /// E0269 for the type `dyn name` written anywhere else, at `span`.
    pub(crate) fn dyn_not_here(&mut self, name: Path, span: Span) -> Ty {
        // What is wrong with the trait itself comes first.
        if self.resolve_dyn(name) != Ty::ERROR {
            let text = self.path_text(name);
            let msg =
                format!("`dyn {text}` can only be the contents of a `Box`, an `Rc` or a reference");
            self.err(
                Diagnostic::error("E0269", msg)
                    .primary(span, "the size of such a value isn't known")
                    .hint(format!(
                        "write `Box[dyn {text}]`, or `&dyn {text}` for a parameter"
                    )),
            );
        }
        Ty::ERROR
    }

    /// The type `dyn name`; `Ty::ERROR` if there is no such trait (E0204,
    /// E0260), or if it can't be used that way (E0268, E0270).
    fn resolve_dyn(&mut self, name: Path) -> Ty {
        if !self.check_path(name, PathKind::Trait) {
            return Ty::ERROR;
        }
        let text = self.path_text(name);
        let Some(bound) = self.find_trait(name) else {
            let d = match self.type_not_trait(name) {
                Some(d) => d,
                None => {
                    let msg = format!("cannot find trait `{text}` in this scope");
                    let d = Diagnostic::error("E0204", msg).primary(name.span(), "not found");
                    self.similar_name_hint(d, name.name.sym, self.trait_names())
                }
            };
            self.err(d);
            return Ty::ERROR;
        };
        let (label, method) = match bound {
            Bound::Hash | Bound::Display => return self.t.tcx.intern(TyKind::Dyn(bound)),
            Bound::User(t) => match self.dyn_problem(t) {
                None => return self.t.tcx.intern(TyKind::Dyn(bound)),
                // Once for each trait.
                Some((label, span)) if self.not_dyn.insert(t) => (label, Some(span)),
                Some(_) => return Ty::ERROR,
            },
            Bound::Drop => {
                self.err(
                    Diagnostic::error("E0270", "`Drop` can't be used with `dyn`")
                        .primary(name.span(), "`drop` can't be called")
                        .note("every value is cleaned up when it goes away, whatever its type is"),
                );
                return Ty::ERROR;
            }
            Bound::Clone => ("`clone` returns `Self`".to_string(), None),
            Bound::Copy => ("a copy has the type `Self`".to_string(), None),
            Bound::Eq => ("`eq` takes another `Self`".to_string(), None),
            Bound::Ord => ("`cmp` takes another `Self`".to_string(), None),
        };
        let msg = format!("the trait `{text}` can't be used with `dyn`");
        let d = Diagnostic::error("E0268", msg);
        let d = match method {
            Some(span) => d
                .primary(name.span(), "not possible for this trait")
                .secondary(span, label),
            None => d.primary(name.span(), label),
        };
        self.err(
            d.note(format!(
                "a method of a `dyn {text}` is called without knowing what type `Self` is, so it needs `&self` or `&mut self`, and no other `Self`"
            ))
            .hint(format!("use a type parameter instead: `T: {text}`")),
        );
        Ty::ERROR
    }

    /// Whether there is a type `dyn path`, for hints.
    pub(crate) fn can_be_dyn(&self, path: Path) -> bool {
        match self.find_trait(path) {
            Some(Bound::User(t)) => self.dyn_problem(t).is_none(),
            Some(Bound::Hash | Bound::Display) => true,
            Some(Bound::Copy | Bound::Clone | Bound::Eq | Bound::Ord | Bound::Drop) | None => false,
        }
    }

    /// The first method of the trait `t` that can't be called without
    /// knowing what `Self` is: what is wrong with it, and where. Goes by the
    /// source, because types are resolved before the methods are collected.
    fn dyn_problem(&self, t: TraitId) -> Option<(String, Span)> {
        let item = self.trait_items.iter().find(|(_, id)| **id == t);
        let Some(Item::Trait(decl)) = item.map(|(&item, _)| &self.m.items[item]) else {
            unreachable!("every trait of the program has a declaration");
        };
        decl.fns.iter().find_map(|f| {
            let name = self.name(f.name.sym);
            let types = f.params.iter().map(|p| &p.ty).chain(&f.ret);
            let label = match f.receiver.map(|r| r.kind) {
                None => format!("`{name}` has no `self`"),
                Some(ReceiverKind::Value) => format!("`{name}` takes `self` by value"),
                Some(ReceiverKind::Ref | ReceiverKind::RefMut) => {
                    let mut types = types;
                    if types.any(|t| self.mentions_self(t)) {
                        format!("the signature of `{name}` mentions `Self`")
                    } else if !f.generics.is_empty() {
                        // Not supported in any trait yet.
                        format!("`{name}` has type parameters")
                    } else {
                        return None;
                    }
                }
            };
            Some((label, f.name.span))
        })
    }

    fn mentions_self(&self, t: &TypeExpr) -> bool {
        match &t.kind {
            TypeExprKind::Named(path) => self.name(path.name.sym) == "Self",
            TypeExprKind::Unit | TypeExprKind::Dyn(_) | TypeExprKind::Never => false,
            TypeExprKind::Tuple(ts) | TypeExprKind::Generic(_, ts) => {
                ts.iter().any(|t| self.mentions_self(t))
            }
            TypeExprKind::Ref(_, t) => self.mentions_self(t),
            TypeExprKind::Fn { params, ret, .. } => {
                let mut all = params.iter().chain(ret.as_deref());
                all.any(|t| self.mentions_self(t))
            }
        }
    }

    /// E0269 for `what`, an operation at `span` that needs the size of a
    /// value, if `ty` is a `dyn` type. Returns true if it is.
    pub(crate) fn needs_size(&mut self, ty: Ty, span: Span, what: &str) -> bool {
        if self.t.tcx.dyn_of(ty).is_none() {
            return false;
        }
        let name = self.ty_name(ty);
        let hint = match what {
            "`Box.new`" | "`Rc.new`" => format!(
                "leave the type away: `{}(value)` is converted where a `{}[{name}]` is wanted",
                what.trim_matches('`'),
                what.trim_start_matches('`').trim_end_matches(".new`"),
            ),
            "`Rc.try_unwrap`" => "its methods can be called where it is".to_string(),
            "`chan`" => format!("send a `Box[{name}]` instead"),
            METHOD_VALUE => {
                format!("call the method in a closure or a function that takes a `&{name}`")
            }
            _ => format!("move or exchange the whole `Box[{name}]` instead"),
        };
        self.err(
            Diagnostic::error("E0269", format!("{what} needs a value whose size is known"))
                .primary(
                    span,
                    format!("this is a `{name}`, which can be of any size"),
                )
                .hint(hint),
        );
        true
    }

    // ----- conversions ---------------------------------------------------

    /// The type of the value of `e`, which is a `found`, where an `expected`
    /// is wanted: a `Box[Circle]` becomes a `Box[dyn Shape]`, and an `Rc`
    /// likewise. That is recorded for lowering. E0241 if the type doesn't
    /// have the trait.
    pub(crate) fn make_dyn(&mut self, e: ExprId, found: Ty, expected: Ty) -> Ty {
        let tcx = &self.t.tcx;
        let held = match (tcx.kind(expected), tcx.kind(found)) {
            (TyKind::Box(d), TyKind::Box(ty)) | (TyKind::Rc(d), TyKind::Rc(ty)) => {
                tcx.dyn_of(*d).map(|b| (b, *ty))
            }
            _ => None,
        };
        let Some((bound, ty)) = held else {
            return found;
        };
        if tcx.dyn_of(ty).is_some() || tcx.has_error(ty) || tcx.contains_ref(ty) {
            return found;
        }
        if self.implements(ty, bound, self.span(e)) {
            self.t.dyn_values.insert(e, expected);
        }
        expected
    }

    /// Whether a `ty` can become a `dyn` type of the trait `b`; E0241 at
    /// `span` if not.
    fn implements(&mut self, ty: Ty, b: Bound, span: Span) -> bool {
        let Err(missing) = self.t.tcx.find_impl(b, ty) else {
            return true;
        };
        let (name, bound) = (self.ty_name(ty), self.t.tcx.bound_name(b));
        let d = Diagnostic::error("E0241", format!("`{name}` doesn't implement `{bound}`"))
            .primary(span, format!("this would become a `dyn {bound}`"));
        let d = self.missing_note(d, ty, missing);
        let d = self.with_bound_hint(d, ty, b);
        self.err(d);
        false
    }

    /// How many boxes and `Rc`s to look through from the type `inner`, which
    /// a reference points to, to the first type that can become the `dyn`
    /// type of the trait `b`. With `to_mut`, an `Rc` isn't looked through.
    pub(crate) fn boxes_to_dyn(&self, mut inner: Ty, b: Bound, to_mut: bool) -> Option<u32> {
        let tcx = &self.t.tcx;
        let mut boxes = 0;
        loop {
            let known = tcx.dyn_of(inner).is_none() && !tcx.contains_ref(inner);
            if known && !tcx.has_error(inner) && tcx.satisfies(inner, b) {
                return Some(boxes);
            }
            inner = match tcx.box_inner(inner) {
                Some(boxed) => boxed,
                None if to_mut => return None,
                None => tcx.rc_inner(inner)?,
            };
            boxes += 1;
        }
    }

    /// E0241 for the argument `a`, a reference of type `found`, where a
    /// `&dyn T` is wanted that what it points to can't become. False if
    /// something else is wrong.
    pub(crate) fn not_a_dyn_arg(&mut self, a: ExprId, found: Ty, param: Ty) -> bool {
        let tcx = &self.t.tcx;
        let wanted = tcx.pointee(param).and_then(|(d, _)| tcx.dyn_of(d));
        let (Some(bound), Some((inner, _))) = (wanted, tcx.pointee(found)) else {
            return false;
        };
        let ty = tcx.auto_deref(inner);
        if tcx.dyn_of(ty).is_some() || tcx.has_error(ty) || tcx.contains_ref(ty) {
            return false;
        }
        !self.implements(ty, bound, self.span(a))
    }

    /// Whether `ty` mentions a `dyn` type.
    pub(crate) fn mentions_dyn(&self, ty: Ty) -> bool {
        let tcx = &self.t.tcx;
        let parts = tcx.parts(tcx.kind(ty));
        tcx.dyn_of(ty).is_some() || parts.iter().any(|&t| self.mentions_dyn(t))
    }

    /// The hint for a `found` where an `expected` with a `dyn` type in it is
    /// wanted. `text` is the expression, if it is short.
    pub(crate) fn dyn_mismatch_hint(
        &self,
        text: Option<String>,
        found: Ty,
        expected: Ty,
    ) -> Option<String> {
        let tcx = &self.t.tcx;
        let to = self.ty_name(expected);
        if let Some(inner) = tcx.dyn_inside(expected) {
            let bound = tcx.dyn_of(inner)?;
            let x = text.unwrap_or_else(|| "value".to_string());
            return match tcx.kind(expected) {
                TyKind::Ref(mutable, _) if self.boxes_to_dyn(found, bound, *mutable).is_some() => {
                    let amp = if *mutable { "&mut " } else { "&" };
                    Some(format!("borrow it: `{amp}{x}`"))
                }
                TyKind::Box(_) if tcx.satisfies(found, bound) => {
                    Some(format!("put it in a box: `Box.new({x})`"))
                }
                TyKind::Rc(_) if tcx.satisfies(found, bound) => {
                    Some(format!("put it in an `Rc`: `Rc.new({x})`"))
                }
                _ => None,
            };
        }
        // `Vec[Box[Circle]]` for `Vec[Box[dyn Shape]]`.
        let becomes = |found: Ty, expected: Ty| {
            let d = tcx.dyn_inside(expected)?;
            let same = match (tcx.kind(expected), tcx.kind(found)) {
                (TyKind::Box(_), TyKind::Box(ty)) | (TyKind::Rc(_), TyKind::Rc(ty)) => *ty,
                _ => return None,
            };
            tcx.satisfies(same, tcx.dyn_of(d)?).then_some(())
        };
        let (a, b) = (tcx.kind(found), tcx.kind(expected));
        let pairs = tcx.parts(a).iter().zip(tcx.parts(b));
        let alike = std::mem::discriminant(a) == std::mem::discriminant(b);
        if !alike || !pairs.into_iter().any(|(&a, &b)| becomes(a, b).is_some()) {
            return None;
        }
        Some(match b {
            TyKind::Ref(..) => format!(
                "only a value of its own is converted, not one behind a reference: make it a `{}` first",
                to.trim_start_matches('&').trim_start_matches("mut ")
            ),
            _ => format!(
                "values are converted one at a time, not inside another one: build it as a `{to}` from the start"
            ),
        })
    }

    /// The hint for two values `a` and `b` that should have the same type,
    /// and could have it as boxes of one `dyn` type.
    pub(crate) fn common_dyn_hint(&self, a: Ty, b: Ty) -> Option<String> {
        let tcx = &self.t.tcx;
        let (of, x, y) = match (tcx.kind(a), tcx.kind(b)) {
            (TyKind::Box(x), TyKind::Box(y)) => ("Box", *x, *y),
            (TyKind::Rc(x), TyKind::Rc(y)) => ("Rc", *x, *y),
            _ => return None,
        };
        let known = |ty| tcx.dyn_of(ty).is_none() && !tcx.has_error(ty);
        if !known(x) || !known(y) {
            return None;
        }
        let t = self.own_traits().into_iter().find(|&t| {
            let b = Bound::User(t);
            tcx.satisfies(x, b) && tcx.satisfies(y, b) && self.dyn_problem(t).is_none()
        })?;
        Some(format!(
            "both have the trait `{0}`: say that `{of}[dyn {0}]` is wanted, e.g. `let x: Vec[{of}[dyn {0}]] = ...`",
            tcx.bound_name(Bound::User(t))
        ))
    }
}
