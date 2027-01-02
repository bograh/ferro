//! Patterns: checking them against a type, their bindings, and the
//! expressions built on them (`match`, `if let`, `while let`).

use std::collections::HashMap;

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::{Checker, LoopCx, LoopKind};
use crate::exhaust::{self, Ctor, DPat};
use crate::generics::TypeRef;
use crate::packages::PathKind;
use crate::{BuiltinEnum, LocalId, Ty, TyKind};

/// How a binding captures the value it matches. Matching a structural
/// pattern against a reference looks through the reference, and bindings
/// below it then borrow non-Copy values instead of copying them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BindMode {
    Value,
    /// Through a `&` (`false`) or `&mut` (`true`) reference.
    Ref(bool),
}

/// The bindings a pattern introduces, in order.
#[derive(Default)]
struct Bindings {
    list: Vec<(Symbol, LocalId, Span)>,
    /// While checking the second and later alternatives of an or-pattern:
    /// the locals of the first alternative, reused for the same names.
    reuse: HashMap<Symbol, LocalId>,
}

impl Checker<'_> {
    /// Checks `p` against `ty` and brings its bindings into the innermost
    /// scope. `mutable` makes every binding mutable (`var`).
    pub(crate) fn bind_pat(&mut self, p: PatId, ty: Ty, mutable: bool) {
        let mut b = Bindings::default();
        self.pat(p, ty, BindMode::Value, mutable, &mut b);
        let scope = self.scopes.last_mut().unwrap();
        for (sym, local, _) in b.list {
            scope.insert(sym, local);
        }
    }

    fn pat(&mut self, p: PatId, ty: Ty, mode: BindMode, mutable: bool, b: &mut Bindings) {
        let span = self.m.pat(p).span;
        let kind = &self.m.pat(p).kind;
        // A bare name is a unit variant if the (dereferenced) type is an
        // enum with a variant of that name.
        // `var x` is always a binding.
        let unit_variant = match kind {
            PatKind::Binding(name, false) => self.variant_of(self.t.tcx.strip_refs(ty), name.sym),
            _ => None,
        };
        let structural =
            !matches!(kind, PatKind::Wild | PatKind::Binding(..)) || unit_variant.is_some();
        let (ty, mode) = if structural {
            self.peel_refs(ty, mode)
        } else {
            (ty, mode)
        };
        self.t.pat_ty[p.0 as usize] = ty;
        if ty == Ty::ERROR {
            // Still bind names (as errors) so uses don't cascade into E0201.
            self.bind_names_as_error(p, mutable, b);
            return;
        }
        match kind {
            PatKind::Wild => {}
            PatKind::Binding(name, var) => match unit_variant {
                Some(vi) => self.variant_pat(p, ty, vi, None, span, mode, mutable, b),
                None => {
                    // `Some`, `None`, `Ok` and `Err` are never bindings.
                    if BuiltinEnum::of_variant(name.sym).is_some() {
                        let what = format!("variant `{}`", self.name(name.sym));
                        self.pat_mismatch(span, ty, &what);
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                    // Matching an enum, a name that is a variant of another
                    // enum is almost certainly not meant as a catch-all
                    // binding. Against any other type it is just a name.
                    let scrut_is_enum = self
                        .t
                        .tcx
                        .adt_of(self.t.tcx.strip_refs(ty))
                        .is_some_and(|(_, d)| d.is_enum());
                    if scrut_is_enum && let Some(path) = self.find_variant(name.sym) {
                        let what = format!("variant `{path}`");
                        self.pat_mismatch(span, ty, &what);
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                    // Against a box of an enum, the name of one of its
                    // variants is a mistake too: patterns don't look into
                    // boxes, so it would bind the whole box. The same goes
                    // for an `Rc`.
                    let boxed = self.t.tcx.strip_refs(ty);
                    if self.is_opaque_owner(boxed)
                        && let Some(vi) = self.variant_of(self.t.tcx.auto_deref(boxed), name.sym)
                    {
                        let (_, def) = self.t.tcx.adt_of(self.t.tcx.auto_deref(boxed)).unwrap();
                        let what = format!("variant `{}`", self.t.tcx.variant_path(def, vi));
                        self.pat_mismatch(span, ty, &what);
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                    if *var && self.var_through_ref(*name, ty, mode, span) {
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                    self.binding(p, *name, ty, mode, mutable || *var, b)
                }
            },
            PatKind::Tuple(elems) => {
                let elem_tys = match self.t.tcx.tuple_elems(ty) {
                    Some(tys) if tys.len() == elems.len() => tys.to_vec(),
                    // `()` is the only value of its type.
                    None if ty == Ty::UNIT && elems.is_empty() => vec![],
                    _ => {
                        self.pat_mismatch(
                            span,
                            ty,
                            &format!("a tuple pattern with {} element(s)", elems.len()),
                        );
                        vec![Ty::ERROR; elems.len()]
                    }
                };
                for (sub, sub_ty) in elems.iter().zip(elem_tys) {
                    self.pat(*sub, sub_ty, mode, mutable, b);
                }
            }
            PatKind::Lit(lit) => {
                self.lit_pat(*lit, ty, span);
            }
            PatKind::Range(lo, hi) => {
                if matches!(lo, PatLit::Bool(_)) || matches!(hi, PatLit::Bool(_)) {
                    self.err(
                        Diagnostic::error("E0407", "invalid range pattern")
                            .primary(span, "range bounds must be integers or `char`s"),
                    );
                    return;
                }
                // One error per range: a bound of the wrong type usually
                // means both are.
                if !self.lit_pat(*lo, ty, span) || !self.lit_pat(*hi, ty, span) {
                    return;
                }
                if let (Some(l), Some(h)) = (lit_value(*lo), lit_value(*hi))
                    && l > h
                {
                    self.err(
                        Diagnostic::error("E0407", "this range pattern is empty")
                            .primary(span, "the lower bound is greater than the upper bound"),
                    );
                }
            }
            PatKind::Variant {
                enum_name,
                name,
                args,
            } => {
                if let Some(enum_name) = enum_name {
                    let Some(named) = self.type_named(*enum_name) else {
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    };
                    if !self.pattern_type_is(named, ty) {
                        let what = format!("a pattern of type `{}`", self.decl_name(named));
                        self.pat_mismatch(span, ty, &what);
                        self.bind_names_as_error(p, mutable, b);
                        return;
                    }
                }
                let Some(vi) = self.variant_of(ty, name.sym) else {
                    let is_enum = self.t.tcx.adt_of(ty).is_some_and(|(_, d)| d.is_enum());
                    if enum_name.is_none() && BuiltinEnum::of_variant(name.sym).is_some() {
                        let what = format!("variant `{}`", self.name(name.sym));
                        self.pat_mismatch(span, ty, &what);
                    } else if is_enum {
                        let msg = format!(
                            "no variant named `{}` in enum `{}`",
                            self.name(name.sym),
                            self.ty_name(ty)
                        );
                        let d =
                            Diagnostic::error("E0234", msg).primary(name.span, "unknown variant");
                        self.err(self.similar_name_hint(d, name.sym, self.variant_names(ty)));
                    } else {
                        self.pat_mismatch(span, ty, "a variant pattern");
                    }
                    self.bind_names_as_error(p, mutable, b);
                    return;
                };
                self.variant_pat(p, ty, vi, args.as_deref(), name.span, mode, mutable, b);
            }
            PatKind::Struct { name, fields, rest } => {
                self.struct_pat(p, ty, *name, fields, *rest, mode, mutable, b);
            }
            PatKind::Or(alts) => self.or_pat(alts, ty, mode, mutable, b),
        }
    }

    /// Strips references from `ty`, adjusting the binding mode: through a
    /// `&`, bindings borrow immutably even below a `&mut`.
    fn peel_refs(&self, mut ty: Ty, mut mode: BindMode) -> (Ty, BindMode) {
        while let TyKind::Ref(m, inner) = *self.t.tcx.kind(ty) {
            mode = match mode {
                BindMode::Value => BindMode::Ref(m),
                BindMode::Ref(prev) => BindMode::Ref(prev && m),
            };
            ty = inner;
        }
        (ty, mode)
    }

    /// The index of variant `sym` if `ty` is an enum that has one.
    fn variant_of(&self, ty: Ty, sym: Symbol) -> Option<u32> {
        let (_, def) = self.t.tcx.adt_of(ty)?;
        def.variant_index(sym).map(|i| i as u32)
    }

    /// Whether a pattern written with the type name `named` can match a
    /// value of type `ty`. A generic type is named without arguments, which
    /// the matched value gives.
    fn pattern_type_is(&self, named: TypeRef, ty: Ty) -> bool {
        match named {
            TypeRef::Ty(named) => named == ty,
            TypeRef::Template(_) => self.decl_of(ty) == Some(named),
        }
    }

    /// The user type called `path` (or `Self`), reporting E0204 if unknown.
    fn type_named(&mut self, path: Path) -> Option<TypeRef> {
        if !self.check_path(path, PathKind::Type) {
            return None;
        }
        let ty = if self.name(path.name.sym) == "Self" {
            self.self_ty.map(TypeRef::Ty)
        } else {
            self.find_type(path)
        };
        if ty.is_none() {
            let msg = format!("cannot find type `{}` in this scope", self.path_text(path));
            let d = Diagnostic::error("E0204", msg).primary(path.span(), "not found");
            let d = match self.import_span(path.name.sym) {
                Some(_) => d.hint(format!(
                    "`{0}` is a package; name the enum too: `{0}.Enum.Variant`",
                    self.name(path.name.sym)
                )),
                None => self.similar_name_hint(d, path.name.sym, self.type_names()),
            };
            self.err(d);
        }
        ty.filter(|t| *t != TypeRef::Ty(Ty::ERROR))
    }

    fn pat_mismatch(&mut self, span: Span, expected: Ty, found: &str) {
        if matches!(expected, Ty::ERROR | Ty::NEVER) {
            return;
        }
        let msg = format!("expected `{}`, found {found}", self.ty_name(expected));
        let d = Diagnostic::error("E0202", "mismatched types").primary(span, msg);
        let d = if self
            .t
            .tcx
            .box_inner(self.t.tcx.strip_refs(expected))
            .is_some()
        {
            d.hint("patterns don't look into boxes: match on `*b`, or on `&*b` to bind references")
        } else if self
            .t
            .tcx
            .rc_inner(self.t.tcx.strip_refs(expected))
            .is_some()
        {
            d.hint("patterns don't look into an `Rc`: match on `&*r` to bind references to what it holds")
        } else {
            d
        };
        self.err(d);
    }

    /// Checks a literal pattern against `ty`; false if it reported an error.
    fn lit_pat(&mut self, lit: PatLit, ty: Ty, span: Span) -> bool {
        match lit {
            PatLit::Int(v) if self.t.tcx.is_int(ty) => {
                let it = self.t.tcx.int_ty(ty).unwrap();
                if v < it.min() || v > it.max() {
                    let msg = format!("integer literal is out of range for `{}`", it.name());
                    let label = format!(
                        "the range of `{}` is {}..={}",
                        it.name(),
                        it.min(),
                        it.max()
                    );
                    self.err(Diagnostic::error("E0205", msg).primary(span, label));
                    return false;
                }
                true
            }
            PatLit::Char(_) if ty == Ty::CHAR => true,
            PatLit::Bool(_) if ty == Ty::BOOL => true,
            PatLit::Int(_) => {
                self.pat_mismatch(span, ty, "an integer literal");
                false
            }
            PatLit::Char(_) => {
                self.pat_mismatch(span, ty, "a `char` literal");
                false
            }
            PatLit::Bool(_) => {
                self.pat_mismatch(span, ty, "a `bool` literal");
                false
            }
        }
    }

    fn binding(
        &mut self,
        p: PatId,
        name: Ident,
        ty: Ty,
        mode: BindMode,
        mutable: bool,
        b: &mut Bindings,
    ) {
        let local_ty = match mode {
            BindMode::Ref(m) if !self.t.tcx.is_copy(ty) => self.t.tcx.intern(TyKind::Ref(m, ty)),
            _ => ty,
        };
        self.t.pat_ty[p.0 as usize] = local_ty;
        if let Some(&(_, _, first)) = b.list.iter().find(|(s, _, _)| *s == name.sym) {
            let msg = format!(
                "`{}` is bound more than once in the same pattern",
                self.name(name.sym)
            );
            self.err(
                Diagnostic::error("E0406", msg)
                    .primary(name.span, "bound again here")
                    .secondary(first, "first bound here"),
            );
            return;
        }
        let local = match b.reuse.get(&name.sym) {
            Some(&local) => {
                let first_ty = self.t.local(local).ty;
                if first_ty != local_ty && !matches!(first_ty, Ty::ERROR) && local_ty != Ty::ERROR {
                    let msg = format!(
                        "`{}` has type `{}` here but `{}` in the first alternative",
                        self.name(name.sym),
                        self.ty_name(local_ty),
                        self.ty_name(first_ty)
                    );
                    self.err(
                        Diagnostic::error("E0202", "mismatched types").primary(name.span, msg),
                    );
                }
                local
            }
            None => self.new_local(name, local_ty, mutable),
        };
        self.t.pat_local.insert(p, local);
        b.list.push((name.sym, local, name.span));
    }

    /// E0302 for `var name`, at `span`, if the binding would be a
    /// reference into a value matched through a reference. Returns true if
    /// it reported it.
    fn var_through_ref(&mut self, name: Ident, ty: Ty, mode: BindMode, span: Span) -> bool {
        let BindMode::Ref(m) = mode else {
            return false;
        };
        if self.t.tcx.is_copy(ty) {
            return false;
        }
        let name = self.name(name.sym).to_string();
        let r = if m { "&mut" } else { "&" };
        let msg = format!("`{name}` can't be declared with `var`");
        let d = Diagnostic::error("E0302", msg)
            .primary(span, format!("this binding is a `{r}` into the matched value"))
            .note("the value is matched through a reference, so its parts are borrowed, not copied or moved");
        let d = if m {
            d.hint(format!(
                "change the value through the reference instead: `*{name} = ...`"
            ))
        } else {
            d.hint(format!(
                "to change a copy, make one in the body: `var {name} = {name}.clone()`"
            ))
        };
        self.err(d);
        true
    }

    /// Binds every name in `p` with the error type, so that later uses of
    /// the names don't report E0201. Marking `p` as an error also keeps
    /// the exhaustiveness checks from reporting on it.
    fn bind_names_as_error(&mut self, p: PatId, mutable: bool, b: &mut Bindings) {
        self.t.pat_ty[p.0 as usize] = Ty::ERROR;
        let subs: Vec<PatId> = match &self.m.pat(p).kind {
            // `None` is never a variable.
            PatKind::Binding(name, _) if BuiltinEnum::of_variant(name.sym).is_some() => vec![],
            PatKind::Binding(name, _) => {
                let name = *name;
                if !b.list.iter().any(|(s, _, _)| *s == name.sym) {
                    let local = match b.reuse.get(&name.sym) {
                        Some(&l) => l,
                        None => self.new_local(name, Ty::ERROR, mutable),
                    };
                    self.t.pat_local.insert(p, local);
                    b.list.push((name.sym, local, name.span));
                }
                vec![]
            }
            PatKind::Tuple(elems) => elems.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
            PatKind::Or(alts) => alts[..1].to_vec(),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
        };
        for sub in subs {
            self.bind_names_as_error(sub, mutable, b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn variant_pat(
        &mut self,
        p: PatId,
        ty: Ty,
        vi: u32,
        args: Option<&[PatId]>,
        name_span: Span,
        mode: BindMode,
        mutable: bool,
        b: &mut Bindings,
    ) {
        self.t.pat_variant.insert(p, vi);
        let def = self.t.tcx.adt_of(ty).unwrap().1;
        let field_tys: Vec<Ty> = def.variants()[vi as usize]
            .fields
            .iter()
            .map(|f| f.ty)
            .collect();
        let args = args.unwrap_or(&[]);
        if args.len() != field_tys.len() {
            let msg = format!(
                "variant `{}` has {} field(s), but the pattern has {}",
                self.t.tcx.variant_path(def, vi),
                field_tys.len(),
                args.len()
            );
            self.err(
                Diagnostic::error("E0405", msg)
                    .primary(name_span, format!("expected {} field(s)", field_tys.len())),
            );
        }
        for (i, sub) in args.iter().enumerate() {
            let sub_ty = field_tys.get(i).copied().unwrap_or(Ty::ERROR);
            self.pat(*sub, sub_ty, mode, mutable, b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn struct_pat(
        &mut self,
        p: PatId,
        ty: Ty,
        name: Path,
        fields: &[FieldPat],
        rest: bool,
        mode: BindMode,
        mutable: bool,
        b: &mut Bindings,
    ) {
        let span = self.m.pat(p).span;
        let named = self.type_named(name);
        let matches = named.is_some_and(|named| self.pattern_type_is(named, ty));
        let def = match self.t.tcx.adt_of(ty) {
            Some((_, def)) if matches && !def.is_enum() => def.clone(),
            _ => {
                if let Some(named) = named {
                    let what = format!("a pattern of type `{}`", self.decl_name(named));
                    self.pat_mismatch(span, ty, &what);
                }
                self.bind_names_as_error(p, mutable, b);
                return;
            }
        };
        let mut seen: Vec<(Symbol, Span)> = vec![];
        let mut private = false;
        for f in fields {
            let Some(i) = def.field_index(f.name.sym) else {
                let msg = format!(
                    "struct `{}` has no field named `{}`",
                    self.t.tcx.adt_name(&def),
                    self.name(f.name.sym)
                );
                let d = Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field");
                self.err(self.similar_name_hint(d, f.name.sym, self.field_names(ty)));
                self.bind_names_as_error(f.pat, mutable, b);
                continue;
            };
            if !self.can_use_field(ty, &def.fields()[i]) {
                self.private_field(ty, f.name);
                private = true;
                self.bind_names_as_error(f.pat, mutable, b);
                continue;
            }
            if let Some(&(_, first)) = seen.iter().find(|(s, _)| *s == f.name.sym) {
                let msg = format!(
                    "field `{}` is matched more than once",
                    self.name(f.name.sym)
                );
                self.err(
                    Diagnostic::error("E0223", msg)
                        .primary(f.name.span, "used again here")
                        .secondary(first, "first used here"),
                );
                // Still bind its names so uses don't cascade into E0201.
                self.bind_names_as_error(f.pat, mutable, b);
                continue;
            }
            seen.push((f.name.sym, f.name.span));
            self.pat(f.pat, def.fields()[i].ty, mode, mutable, b);
        }
        if !rest && self.hidden_field(ty).is_some() {
            if !private {
                let msg = format!(
                    "`{}` has private fields, so this pattern must end in `..`",
                    self.t.tcx.adt_name(&def)
                );
                self.err(
                    Diagnostic::error("E0501", msg)
                        .primary(span, "doesn't say that there are other fields")
                        .hint("add `..` at the end"),
                );
            }
        } else if !rest {
            let missing: Vec<String> = def
                .fields()
                .iter()
                .filter(|fd| !seen.iter().any(|(s, _)| *s == fd.sym))
                .map(|fd| format!("`{}`", fd.name))
                .collect();
            if !missing.is_empty() {
                let msg = format!("pattern does not mention field(s) {}", missing.join(", "));
                self.err(
                    Diagnostic::error("E0221", msg)
                        .primary(span, format!("missing {}", missing.join(", ")))
                        .hint("add `..` at the end to ignore the other fields"),
                );
            }
        }
    }

    /// `p | q | ...`: every alternative must bind the same names, with the
    /// same types (E0404, E0202). The names map to the same locals.
    fn or_pat(&mut self, alts: &[PatId], ty: Ty, mode: BindMode, mutable: bool, b: &mut Bindings) {
        let mut first = Bindings {
            list: vec![],
            reuse: b.reuse.clone(),
        };
        self.pat(alts[0], ty, mode, mutable, &mut first);
        let reuse: HashMap<Symbol, LocalId> = first
            .list
            .iter()
            .map(|(s, l, _)| (*s, *l))
            .chain(b.reuse.iter().map(|(s, l)| (*s, *l)))
            .collect();
        for &alt in &alts[1..] {
            let mut other = Bindings {
                list: vec![],
                reuse: reuse.clone(),
            };
            self.pat(alt, ty, mode, mutable, &mut other);
            let alt_span = self.m.pat(alt).span;
            for (sym, _, span) in &first.list {
                if !other.list.iter().any(|(s, _, _)| s == sym) {
                    self.missing_in_alt(*sym, alt_span, *span);
                }
            }
            for (sym, _, span) in &other.list {
                if !first.list.iter().any(|(s, _, _)| s == sym) {
                    let first_span = self.m.pat(alts[0]).span;
                    self.missing_in_alt(*sym, first_span, *span);
                }
            }
        }
        for (sym, local, span) in first.list {
            if let Some(&(_, _, prev)) = b.list.iter().find(|(s, _, _)| *s == sym) {
                let msg = format!(
                    "`{}` is bound more than once in the same pattern",
                    self.name(sym)
                );
                self.err(
                    Diagnostic::error("E0406", msg)
                        .primary(span, "bound again here")
                        .secondary(prev, "first bound here"),
                );
                continue;
            }
            b.list.push((sym, local, span));
        }
    }

    fn missing_in_alt(&mut self, sym: Symbol, alt_span: Span, bound_at: Span) {
        let msg = format!(
            "variable `{}` is not bound in all alternatives",
            self.name(sym)
        );
        self.err(
            Diagnostic::error("E0404", msg)
                .primary(alt_span, "this alternative doesn't bind it")
                .secondary(bound_at, "bound here"),
        );
    }

    // ----- expressions ---------------------------------------------------

    pub(crate) fn match_expr(&mut self, scrut: ExprId, arms: &[Arm], expected: Option<Ty>) -> Ty {
        let scrut_ty = self.expr(scrut);
        let mut result = Ty::NEVER;
        for arm in arms {
            self.scopes.push(HashMap::new());
            self.bind_pat(arm.pat, scrut_ty, false);
            if let Some(g) = arm.guard {
                self.expect(g, Ty::BOOL);
            }
            let hint = if matches!(result, Ty::NEVER | Ty::ERROR) {
                expected
            } else {
                Some(result)
            };
            let ty = self.expr_with(arm.body, hint);
            let span = self.span(arm.body);
            result = self.join(result, ty, span);
            self.scopes.pop();
        }
        self.check_arms(scrut, scrut_ty, arms);
        result
    }

    pub(crate) fn if_let(
        &mut self,
        pat: PatId,
        scrut: ExprId,
        then: &Block,
        els: Option<ExprId>,
        expected: Option<Ty>,
    ) -> Ty {
        let scrut_ty = self.expr(scrut);
        self.scopes.push(HashMap::new());
        self.bind_pat(pat, scrut_ty, false);
        self.check_let_cond(pat, scrut_ty, "if let", "use `let` instead");
        // Without `else`, the block gives `()`.
        let then_ty = self.block(
            then,
            if els.is_none() {
                Some(Ty::UNIT)
            } else {
                expected
            },
        );
        self.scopes.pop();
        self.if_else_ty(then, then_ty, els, expected)
    }

    pub(crate) fn while_let(&mut self, pat: PatId, scrut: ExprId, body: &Block) -> Ty {
        let scrut_ty = self.expr(scrut);
        self.scopes.push(HashMap::new());
        self.bind_pat(pat, scrut_ty, false);
        self.check_let_cond(
            pat,
            scrut_ty,
            "while let",
            "this loop only ends with `break`; use `loop` with a `let` inside",
        );
        self.loops.push(LoopCx {
            kind: LoopKind::While,
            break_ty: None,
            expected: None,
        });
        let ty = self.block(body, Some(Ty::UNIT));
        self.loops.pop();
        self.scopes.pop();
        self.coerce(ty, Ty::UNIT, body.span);
        Ty::UNIT
    }
}

impl Checker<'_> {
    /// `p` as a deconstructed pattern for the exhaustiveness checker, or
    /// `None` if it contains errors (already reported).
    fn dpat(&self, p: PatId) -> Option<DPat> {
        let ty = self.t.pat_ty(p);
        if ty == Ty::ERROR {
            return None;
        }
        let variant = self.t.pat_variant.get(&p).copied();
        Some(match &self.m.pat(p).kind {
            PatKind::Wild => DPat::wild(),
            PatKind::Binding(..) => match variant {
                Some(v) => {
                    // `A` for a variant with fields (E0405).
                    let (_, def) = self.t.tcx.adt_of(ty)?;
                    if !def.variants()[v as usize].fields.is_empty() {
                        return None;
                    }
                    DPat::new(Ctor::Variant(v), vec![])
                }
                None => DPat::wild(),
            },
            PatKind::Variant { args, .. } => {
                let args = args.as_deref().unwrap_or(&[]);
                let (_, def) = self.t.tcx.adt_of(ty)?;
                let v = variant?;
                if def.variants()[v as usize].fields.len() != args.len() {
                    return None;
                }
                let fields = args.iter().map(|a| self.dpat(*a)).collect::<Option<_>>()?;
                DPat::new(Ctor::Variant(v), fields)
            }
            PatKind::Tuple(elems) => {
                // A type that the pattern doesn't fit (E0202) shows only
                // here if the pattern is `()`: it has no element of type
                // `ERROR`.
                let fits = match self.t.tcx.tuple_elems(ty) {
                    Some(tys) => tys.len() == elems.len(),
                    None => ty == Ty::UNIT && elems.is_empty(),
                };
                if !fits {
                    return None;
                }
                let fields = elems.iter().map(|e| self.dpat(*e)).collect::<Option<_>>()?;
                DPat::new(Ctor::Single, fields)
            }
            PatKind::Struct { fields, .. } => {
                let (_, def) = self.t.tcx.adt_of(ty)?;
                // One sub-pattern per declared field; unmentioned ones are `_`.
                let mut subs = vec![DPat::wild(); def.fields().len()];
                for f in fields {
                    let i = def.field_index(f.name.sym)?;
                    subs[i] = self.dpat(f.pat)?;
                }
                DPat::new(Ctor::Single, subs)
            }
            PatKind::Lit(PatLit::Bool(b)) => DPat::new(Ctor::Bool(*b), vec![]),
            PatKind::Lit(l) => {
                let v = lit_value(*l)?;
                DPat::new(Ctor::Range(v, v), vec![])
            }
            PatKind::Range(lo, hi) => {
                let (lo, hi) = (lit_value(*lo)?, lit_value(*hi)?);
                if lo > hi {
                    return None;
                }
                DPat::new(Ctor::Range(lo, hi), vec![])
            }
            PatKind::Or(alts) => {
                let alts = alts.iter().map(|a| self.dpat(*a)).collect::<Option<_>>()?;
                DPat::new(Ctor::Or, alts)
            }
        })
    }

    /// True if `p` matches every value of type `ty`. Patterns with errors
    /// count as irrefutable, so they don't cause a second error.
    pub(crate) fn irrefutable(&self, p: PatId, ty: Ty) -> bool {
        match self.dpat(p) {
            Some(d) => exhaust::is_irrefutable(&self.t.tcx, ty, &d),
            None => true,
        }
    }

    /// Reports a `match` that doesn't cover every value (E0401) and arms
    /// that can never run (W0402).
    fn check_arms(&mut self, scrut: ExprId, scrut_ty: Ty, arms: &[Arm]) {
        // An arm that failed to parse leaves an `Error` body: the arms are
        // incomplete, so missing cases would be false alarms.
        let malformed = arms
            .iter()
            .any(|a| matches!(self.m.expr(a.body).kind, ExprKind::Error));
        if scrut_ty == Ty::ERROR || malformed {
            return;
        }
        let Some(pats) = arms
            .iter()
            .map(|a| self.dpat(a.pat).map(|d| (d, a.guard.is_some())))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let report = exhaust::check_match(&self.t.tcx, scrut_ty, &pats);
        for i in report.unreachable {
            let span = self.m.pat(arms[i].pat).span;
            self.err(
                Diagnostic::warning("W0402", "unreachable pattern")
                    .primary(span, "this arm can never run")
                    .note("the arms above it already match every value it matches"),
            );
        }
        if !report.missing.is_empty() {
            let span = self.span(scrut);
            let list = witness_list(&report.missing);
            // The `match` the parser made for a closure parameter written
            // as a pattern, on its hidden name.
            let param = matches!(self.m.expr(scrut).kind,
                ExprKind::Name(sym) if self.name(sym).contains(' '));
            if param {
                let msg = format!("refutable pattern in a closure parameter: {list} not covered");
                self.err(
                    Diagnostic::error("E0401", msg)
                        .primary(span, "this pattern doesn't match every value")
                        .hint("take the parameter whole, and use `match` or `if let` in the body"),
                );
                return;
            }
            let msg = format!("non-exhaustive patterns: {list} not covered");
            self.err(
                Diagnostic::error("E0401", msg)
                    .primary(span, "no arm matches these values")
                    .hint(
                        "add arms for the missing cases, or a `_ =>` arm to match everything else",
                    ),
            );
        }
    }

    /// W0403 for an `if let` / `while let` whose pattern always matches.
    fn check_let_cond(&mut self, pat: PatId, ty: Ty, what: &str, instead: &str) {
        let Some(d) = self.dpat(pat) else {
            return;
        };
        if ty == Ty::ERROR || !exhaust::is_irrefutable(&self.t.tcx, ty, &d) {
            return;
        }
        let span = self.m.pat(pat).span;
        self.err(
            Diagnostic::warning("W0403", format!("irrefutable `{what}` pattern"))
                .primary(span, "this pattern always matches")
                .hint(instead.to_string()),
        );
    }
}

/// `` `A` ``, `` `A` and `B` ``, `` `A`, `B` and `C` ``, or the first
/// three and "more" when the list was cut short.
fn witness_list(missing: &[String]) -> String {
    let quoted: Vec<String> = missing
        .iter()
        .take(exhaust::MAX_WITNESSES)
        .map(|m| format!("`{m}`"))
        .collect();
    if missing.len() > exhaust::MAX_WITNESSES {
        return format!("{} and more", quoted.join(", "));
    }
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => quoted.join(""),
    }
}

/// The value of an integer or `char` literal, for range checks.
pub(crate) fn lit_value(l: PatLit) -> Option<i128> {
    match l {
        PatLit::Int(v) => Some(v),
        PatLit::Char(c) => Some(c as i128),
        PatLit::Bool(_) => None,
    }
}
