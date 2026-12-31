//! Types that would have no end, found in their declarations.
//!
//! - A type that contains itself by value has infinite size (E0229):
//!   `type A struct { a: A }`, or through a type argument,
//!   `type A struct { a: Option[A] }`.
//! - A template that mentions itself with ever larger type arguments needs
//!   endlessly many instances (E0242):
//!   `type D[T] struct { x: Option[Box[D[Vec[T]]]] }`.
//!
//! The second is a question about a graph of type parameters. When `D[T]`
//! mentions `E[Vec[T]]`, `T` goes into the parameter of `E`, and grows on
//! the way. Instances are endless exactly when some parameter can come back
//! to itself after growing. Generic functions that call each other need the
//! same check, with an edge for each type argument of a call.
//!
//! Instances that end can still be far too many (E0242 too):
//!
//! ```text
//! type A[T] struct { x: Box[B[Vec[T]]], y: Box[B[Box[T]]] }
//! type B[T] struct { x: Box[C[Vec[T]]], y: Box[C[Box[T]]] }
//! ```
//!
//! and so on doubles them with every type. There is no short cut for that:
//! `finish_decls` makes the instances that each declaration needs, and
//! stops at a limit.

use std::collections::{HashMap, HashSet};

use crate::{AdtId, AdtKind, ParamId, TemplateId, Ty, TyCtx, TyKind};

/// A use of the parameter `from` in the type argument for `to`. The caller
/// numbers the parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamEdge {
    pub from: u32,
    pub to: u32,
    /// The argument is larger than the parameter: `Vec[T]`, not `T`.
    pub grows: bool,
}

/// A field whose type makes the instances of its template endless.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndlessField {
    pub template: TemplateId,
    /// The variant that has the field, in an enum.
    pub variant: Option<u32>,
    pub field: u32,
}

/// How many instances a template may need, for one choice of its own type
/// arguments. Real types need a few.
pub const MAX_FROM_ONE: usize = 10_000;

/// What `finish_decls` found wrong with the program's templates.
#[derive(Debug, Default)]
pub struct BadDecls {
    /// The fields that need endlessly many instances.
    pub fields: Vec<EndlessField>,
    /// The templates that need more than `MAX_FROM_ONE`. Those that only
    /// mention one of them aren't listed.
    pub large: Vec<TemplateId>,
}

/// The indices of the edges that grow and are part of a cycle, in order.
/// There are endlessly many instances if there is one.
pub fn endless_edges(edges: &[ParamEdge]) -> Vec<usize> {
    let group = cycle_groups(edges);
    (0..edges.len())
        .filter(|&i| edges[i].grows && group[&edges[i].from] == group[&edges[i].to])
        .collect()
}

/// Puts the parameters into groups: two are in the same group if each can
/// be reached from the other. (Kosaraju's algorithm, without recursion.)
fn cycle_groups(edges: &[ParamEdge]) -> HashMap<u32, usize> {
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut prev: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in edges {
        next.entry(e.from).or_default().push(e.to);
        prev.entry(e.to).or_default().push(e.from);
    }
    // The parameters in the order in which a depth-first search is done
    // with them.
    let mut done = vec![];
    let mut seen = HashSet::new();
    for start in edges.iter().map(|e| e.from) {
        if !seen.insert(start) {
            continue;
        }
        let mut path = vec![(start, 0)];
        while let Some((p, i)) = path.last_mut() {
            let p = *p;
            match next.get(&p).and_then(|to| to.get(*i)) {
                Some(&to) => {
                    *i += 1;
                    if seen.insert(to) {
                        path.push((to, 0));
                    }
                }
                None => {
                    done.push(p);
                    path.pop();
                }
            }
        }
    }
    let mut group = HashMap::new();
    for (n, &start) in done.iter().rev().enumerate() {
        let mut todo = vec![start];
        while let Some(p) = todo.pop() {
            if group.contains_key(&p) {
                continue;
            }
            group.insert(p, n);
            todo.extend(prev.get(&p).into_iter().flatten());
        }
    }
    group
}

impl TyCtx {
    /// Ends the declaration of the program's types: finds the fields that
    /// need endlessly many instances and the templates that need too many
    /// (E0242), and fills in the instances made since `begin_decls`. The
    /// type of each field found, and of each field of the templates found,
    /// becomes `Ty::ERROR`, so that what is left ends and no other error
    /// follows.
    pub fn finish_decls(&mut self) -> BadDecls {
        let fields = self.endless_fields();
        for f in &fields {
            self.forget_field_ty(f);
        }
        let mut large = vec![];
        // No template needs too many if all of them together don't.
        if !self.fill_up_to(MAX_FROM_ONE) {
            for t in self.templates_inside_out() {
                if self.needs_too_many(t) {
                    self.forget_fields(t);
                    large.push(t);
                }
            }
        }
        self.fill_deferred();
        BadDecls { fields, large }
    }

    /// Makes the instances that `t`, applied to its own parameters, needs.
    /// Returns true, and gives up on the rest, if there are more than
    /// `MAX_FROM_ONE`. Any other arguments need no more instances than
    /// these. Types without parameters aren't counted: they follow from
    /// the ones written in the program, not from `t`.
    fn needs_too_many(&mut self, t: TemplateId) -> bool {
        let start = self.template_ty(t);
        let mut seen = HashSet::from([start]);
        let mut found: Vec<AdtId> = vec![];
        let mut todo = vec![start];
        while let Some(ty) = todo.pop() {
            let mut next = self.parts(self.kind(ty)).to_vec();
            if let TyKind::Adt(id) = *self.kind(ty) {
                found.push(id);
                if found.len() <= MAX_FROM_ONE {
                    self.fill(id);
                    next.extend(self.adt(id).all_field_tys());
                }
            }
            for ty in next {
                if self.has_param(ty) && seen.insert(ty) {
                    todo.push(ty);
                }
            }
        }
        let too_many = found.len() > MAX_FROM_ONE;
        if too_many {
            for id in found {
                self.give_up_on(id);
            }
        }
        too_many
    }

    /// The templates in an order in which each comes after those it
    /// mentions, except in a cycle. So the innermost of several that need
    /// too many instances is found first.
    fn templates_inside_out(&self) -> Vec<TemplateId> {
        let mentions = |t: TemplateId| -> Vec<TemplateId> {
            let fields = self.template(t).kind.all_field_tys().into_iter();
            let parts = fields.flat_map(|ty| self.parts_with_params(ty));
            let adts = parts.filter_map(|ty| self.adt_of(ty));
            adts.filter_map(|(_, def)| def.generic.as_ref().map(|(t, _)| *t))
                .collect()
        };
        let mut order = vec![];
        let mut seen = HashSet::new();
        for t in (0..self.templates().len() as u32).map(TemplateId) {
            if !seen.insert(t) {
                continue;
            }
            let mut path = vec![(t, mentions(t).into_iter())];
            while let Some((t, rest)) = path.last_mut() {
                match rest.next() {
                    Some(inner) => {
                        if seen.insert(inner) {
                            path.push((inner, mentions(inner).into_iter()));
                        }
                    }
                    None => {
                        order.push(*t);
                        path.pop();
                    }
                }
            }
        }
        order
    }

    fn endless_fields(&self) -> Vec<EndlessField> {
        let mut edges = vec![];
        let mut origins = vec![];
        for (t, def) in self.templates().iter().enumerate() {
            let mut add = |variant, field: usize, ty| {
                self.add_type_edges(ty, &mut edges);
                let origin = EndlessField {
                    template: TemplateId(t as u32),
                    variant,
                    field: field as u32,
                };
                origins.resize(edges.len(), origin);
            };
            match &def.kind {
                AdtKind::Struct(fields) => {
                    for (i, f) in fields.iter().enumerate() {
                        add(None, i, f.ty);
                    }
                }
                AdtKind::Enum(variants) => {
                    for (vi, v) in variants.iter().enumerate() {
                        for (i, f) in v.fields.iter().enumerate() {
                            add(Some(vi as u32), i, f.ty);
                        }
                    }
                }
            }
        }
        let mut fields: Vec<EndlessField> = endless_edges(&edges)
            .into_iter()
            .map(|i| origins[i])
            .collect();
        fields.dedup();
        fields
    }

    /// Adds the edges of every instance of a template that `ty` mentions.
    fn add_type_edges(&self, ty: Ty, edges: &mut Vec<ParamEdge>) {
        for part in self.parts_with_params(ty) {
            if let TyKind::Adt(id) = self.kind(part)
                && let Some((t, args)) = &self.adt(*id).generic
            {
                let params = &self.template(*t).params;
                for (from, i, grows) in self.param_uses(args) {
                    let (from, to) = (from.0, params[i].0);
                    edges.push(ParamEdge { from, to, grows });
                }
            }
        }
    }

    /// Each use of a parameter in the type arguments `args`: the parameter,
    /// the index of the argument, and whether the argument is larger than
    /// the parameter.
    pub fn param_uses(&self, args: &[Ty]) -> Vec<(ParamId, usize, bool)> {
        let mut uses = vec![];
        for (i, &arg) in args.iter().enumerate() {
            for part in self.parts_with_params(arg) {
                if let TyKind::Param(p) = *self.kind(part) {
                    uses.push((p, i, part != arg));
                }
            }
        }
        uses
    }

    /// True if a value of the declared type `ty` contains, by value, a value
    /// of the same type, or of the same template with any type arguments:
    /// `D[T]` never ends if it contains a `D[String]`, which contains one
    /// itself (E0229). For a template, `ty` is `template_ty`; the size of
    /// the arguments themselves isn't its concern. Boxes, vectors and
    /// `Rc`s hold their contents on the heap, so they don't count, and a
    /// function holds no value of the types it takes and returns.
    ///
    /// Call it after `finish_decls`, when every type has its fields.
    pub fn contains_itself(&self, ty: Ty) -> bool {
        let mut seen = HashSet::new();
        let mut todo = self.held_by_value(ty);
        while let Some(t) = todo.pop() {
            if self.same_decl(t, ty) {
                return true;
            }
            if seen.insert(t) {
                todo.extend(self.held_by_value(t));
            }
        }
        false
    }

    /// The types of the values directly inside a value of type `ty`.
    fn held_by_value(&self, ty: Ty) -> Vec<Ty> {
        match self.kind(ty) {
            TyKind::Tuple(elems) | TyKind::Env(elems) => elems.clone(),
            TyKind::Adt(id) => self.adt(*id).all_field_tys(),
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Param(_)
            | TyKind::Ref(..)
            | TyKind::Box(_)
            | TyKind::String
            | TyKind::Vec(_)
            | TyKind::Fn { .. }
            | TyKind::FnRef { .. }
            | TyKind::Rc(_)
            | TyKind::Task(_)
            | TyKind::Mutex(_)
            | TyKind::Chan(..)
            | TyKind::Dyn(_)
            | TyKind::Never
            | TyKind::Error => vec![],
        }
    }

    /// True if `a` and `b` come from the same type declaration.
    fn same_decl(&self, a: Ty, b: Ty) -> bool {
        let template = |ty| {
            let (_, def) = self.adt_of(ty)?;
            def.generic.as_ref().map(|(t, _)| *t)
        };
        a == b || template(a).is_some_and(|t| template(b) == Some(t))
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::Span;
    use ferro_syntax::Symbol;

    use super::*;
    use crate::{AdtDef, AdtTemplate, FieldDef, ParamDef, VariantDef};

    fn edge(from: u32, to: u32, grows: bool) -> ParamEdge {
        ParamEdge { from, to, grows }
    }

    #[test]
    fn cycles_that_grow() {
        // Calling oneself with the same type, or a larger one.
        assert!(endless_edges(&[edge(0, 0, false)]).is_empty());
        assert_eq!(endless_edges(&[edge(0, 0, true)]), [0]);
        // A cycle of two that grows once on the way.
        let two = [edge(0, 1, false), edge(1, 0, true), edge(1, 2, true)];
        assert_eq!(endless_edges(&two), [1]);
        // Growing without a way back.
        let line = [edge(0, 1, true), edge(1, 2, true), edge(3, 0, true)];
        assert!(endless_edges(&line).is_empty());
        // Two cycles joined by an edge that grows.
        let joined = [
            edge(0, 1, false),
            edge(1, 0, false),
            edge(1, 2, true),
            edge(2, 3, false),
            edge(3, 2, false),
        ];
        assert!(endless_edges(&joined).is_empty());
        assert!(endless_edges(&[]).is_empty());
        // Long enough to overflow the stack if the search recursed.
        let n = 20_000;
        let mut ring: Vec<ParamEdge> = (0..n).map(|i| edge(i, (i + 1) % n, false)).collect();
        assert!(endless_edges(&ring).is_empty());
        ring[7].grows = true;
        assert_eq!(endless_edges(&ring), [7]);
    }

    /// Declares structs that can mention each other.
    struct Decls {
        tcx: TyCtx,
    }

    impl Decls {
        fn new() -> Decls {
            let mut tcx = TyCtx::new();
            tcx.begin_decls();
            Decls { tcx }
        }

        /// A template with one parameter, whose type is returned too.
        fn template(&mut self, name: &str) -> (TemplateId, Ty) {
            let p = self.tcx.add_param(ParamDef {
                name: "T".into(),
                span: Span::default(),
                bounds: vec![],
            });
            let t = self.tcx.add_template(AdtTemplate {
                name: name.into(),
                span: Span::default(),
                home: None,
                params: vec![p],
                kind: AdtKind::Struct(vec![]),
                builtin: None,
            });
            (t, self.tcx.param_ty(p))
        }

        fn plain(&mut self, name: &str) -> Ty {
            self.tcx.add_adt(AdtDef {
                name: name.into(),
                span: Span::default(),
                home: None,
                kind: AdtKind::Struct(vec![]),
                builtin: None,
                generic: None,
            })
        }

        fn app(&mut self, t: TemplateId, arg: Ty) -> Ty {
            self.tcx.instance(t, vec![arg])
        }

        fn boxed(&mut self, ty: Ty) -> Ty {
            self.tcx.intern(TyKind::Box(ty))
        }

        fn vec(&mut self, ty: Ty) -> Ty {
            self.tcx.intern(TyKind::Vec(ty))
        }

        fn fields(&mut self, t: TemplateId, tys: &[Ty]) {
            self.tcx.set_template_kind(t, AdtKind::Struct(defs(tys)));
        }

        fn plain_fields(&mut self, ty: Ty, tys: &[Ty]) {
            let (id, _) = self.tcx.adt_of(ty).unwrap();
            self.tcx.set_adt_kind(id, AdtKind::Struct(defs(tys)));
        }

        fn finish(&mut self) -> Vec<EndlessField> {
            let bad = self.tcx.finish_decls();
            assert_eq!(bad.large, []);
            bad.fields
        }

        /// Whether `t` contains itself, after `finish_decls`.
        fn infinite(&mut self, t: TemplateId) -> bool {
            let ty = self.tcx.template_ty(t);
            self.tcx.contains_itself(ty)
        }
    }

    fn defs(tys: &[Ty]) -> Vec<FieldDef> {
        tys.iter()
            .map(|&ty| FieldDef {
                name: "f".into(),
                sym: Symbol(0),
                ty,
                public: true,
            })
            .collect()
    }

    fn at(template: TemplateId, field: u32) -> EndlessField {
        EndlessField {
            template,
            variant: None,
            field,
        }
    }

    #[test]
    fn endless_template() {
        // type D[T] struct { n: T, x: Option[Box[D[Vec[T]]]] }
        let mut d = Decls::new();
        let (dt, t) = d.template("D");
        let vt = d.vec(t);
        let inner = d.app(dt, vt);
        let boxed = d.boxed(inner);
        let opt = d.tcx.option(boxed);
        d.fields(dt, &[t, opt]);
        assert_eq!(d.finish(), [at(dt, 1)]);
        // What is left is an ordinary type, with no second error.
        let ty = d.app(dt, Ty::I64);
        let (_, def) = d.tcx.adt_of(ty).unwrap();
        assert_eq!(def.all_field_tys(), [Ty::I64, Ty::ERROR]);
        assert!(!d.infinite(dt));
    }

    #[test]
    fn endless_through_another_template_or_an_enum() {
        // type A[T] struct { b: Box[B[(T, T)]] }
        // type B[T] enum { X, Y(int, Vec[A[T]]) }
        let mut d = Decls::new();
        let (a, ta) = d.template("A");
        let (b, tb) = d.template("B");
        let pair = d.tcx.intern(TyKind::Tuple(vec![ta, ta]));
        let inner = d.app(b, pair);
        let boxed = d.boxed(inner);
        d.fields(a, &[boxed]);
        let back = d.app(a, tb);
        let vec = d.vec(back);
        let variant = |fields| VariantDef {
            name: "V".into(),
            sym: Symbol(0),
            span: Span::default(),
            fields,
        };
        let kind = AdtKind::Enum(vec![variant(vec![]), variant(defs(&[Ty::I64, vec]))]);
        d.tcx.set_template_kind(b, kind);
        assert_eq!(d.finish(), [at(a, 0)]);

        // type E[T] enum { V(int, Box[E[Vec[T]]]) }
        let mut d = Decls::new();
        let (e, t) = d.template("E");
        let vt = d.vec(t);
        let inner = d.app(e, vt);
        let boxed = d.boxed(inner);
        let kind = AdtKind::Enum(vec![variant(vec![]), variant(defs(&[Ty::I64, boxed]))]);
        d.tcx.set_template_kind(e, kind);
        let found = EndlessField {
            template: e,
            variant: Some(1),
            field: 1,
        };
        assert_eq!(d.finish(), [found]);
    }

    #[test]
    fn endless_only_in_a_type_argument() {
        // type Id[T] struct {}
        // type D[T] struct { x: Id[D[Id[T]]] }
        let mut d = Decls::new();
        let (id, _) = d.template("Id");
        let (dt, t) = d.template("D");
        let it = d.app(id, t);
        let inner = d.app(dt, it);
        let field = d.app(id, inner);
        d.fields(dt, &[field]);
        assert_eq!(d.finish(), [at(dt, 0)]);
    }

    #[test]
    fn templates_that_end() {
        // type W[T] struct { x: T }
        // type D[T] struct { a: Box[D[int]], b: Box[D[T]], c: W[W[Vec[T]]] }
        let mut d = Decls::new();
        let (w, tw) = d.template("W");
        d.fields(w, &[tw]);
        let (dt, t) = d.template("D");
        let di = d.app(dt, Ty::I64);
        let a = d.boxed(di);
        let same = d.app(dt, t);
        let b = d.boxed(same);
        let vt = d.vec(t);
        let wv = d.app(w, vt);
        let c = d.app(w, wv);
        d.fields(dt, &[a, b, c]);
        assert!(d.finish().is_empty());
        assert!(!d.infinite(dt) && !d.infinite(w));
        // Vectors of vectors of D are fine from outside.
        let vd = d.vec(di);
        assert!(!d.tcx.contains_itself(di));
        assert_ne!(d.app(dt, vd), di);
    }

    #[test]
    fn infinite_size() {
        // type W[T] struct { x: T }
        // type D[T] struct { x: Option[D[String]] }
        // type A struct { x: W[A] }
        // type B struct { x: (int, A), y: W[W[int]] }
        // type C struct { x: W[Vec[C]], y: Box[C] }
        let mut d = Decls::new();
        let (w, tw) = d.template("W");
        d.fields(w, &[tw]);
        let (dt, _) = d.template("D");
        let ds = d.app(dt, Ty::STRING);
        let opt = d.tcx.option(ds);
        d.fields(dt, &[opt]);
        let a = d.plain("A");
        let wa = d.app(w, a);
        d.plain_fields(a, &[wa]);
        let b = d.plain("B");
        let ia = d.tcx.intern(TyKind::Tuple(vec![Ty::I64, a]));
        let wi = d.app(w, Ty::I64);
        let wwi = d.app(w, wi);
        d.plain_fields(b, &[ia, wwi]);
        let c = d.plain("C");
        let vc = d.vec(c);
        let wvc = d.app(w, vc);
        let bc = d.boxed(c);
        d.plain_fields(c, &[wvc, bc]);
        // None of these grows, so filling them in ends.
        assert!(d.finish().is_empty());
        assert!(d.infinite(dt) && d.tcx.contains_itself(a));
        assert!(!d.infinite(w));
        assert!(!d.tcx.contains_itself(b) && !d.tcx.contains_itself(c));
    }

    #[test]
    fn infinite_size_through_two_templates() {
        // type P[T] struct { q: Q[T], x: T }
        // type Q[T] struct { p: Option[P[int]] }
        let mut d = Decls::new();
        let (p, tp) = d.template("P");
        let (q, _) = d.template("Q");
        let qt = d.app(q, tp);
        d.fields(p, &[qt, tp]);
        let pi = d.app(p, Ty::I64);
        let opt = d.tcx.option(pi);
        d.fields(q, &[opt]);
        assert!(d.finish().is_empty());
        assert!(d.infinite(p) && d.infinite(q));
    }
}
