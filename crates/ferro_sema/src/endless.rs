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

use std::collections::{HashMap, HashSet};

use crate::{AdtKind, ParamId, TemplateId, Ty, TyCtx, TyKind};

/// A use of the parameter `from` in the type argument for `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamEdge {
    pub from: ParamId,
    pub to: ParamId,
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
fn cycle_groups(edges: &[ParamEdge]) -> HashMap<ParamId, usize> {
    let mut next: HashMap<ParamId, Vec<ParamId>> = HashMap::new();
    let mut prev: HashMap<ParamId, Vec<ParamId>> = HashMap::new();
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
    /// need endlessly many instances (E0242), then fills in the instances
    /// made since `begin_decls`. The type of each field found becomes
    /// `Ty::ERROR`, so that what is left ends and no other error follows.
    pub fn finish_decls(&mut self) -> Vec<EndlessField> {
        let endless = self.endless_fields();
        for f in &endless {
            self.forget_field_ty(f);
        }
        self.fill_deferred();
        endless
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
                self.add_param_edges(&self.template(*t).params, args, edges);
            }
        }
    }

    /// Adds the edges of one use of a generic item with the parameters
    /// `params` and the type arguments `args`.
    pub fn add_param_edges(&self, params: &[ParamId], args: &[Ty], edges: &mut Vec<ParamEdge>) {
        for (&to, &arg) in params.iter().zip(args) {
            for part in self.parts_with_params(arg) {
                if let TyKind::Param(from) = *self.kind(part) {
                    let grows = part != arg;
                    edges.push(ParamEdge { from, to, grows });
                }
            }
        }
    }

    /// True if a value of the declared type `ty` contains, by value, a value
    /// of the same type, or of the same template with any type arguments:
    /// `D[T]` never ends if it contains a `D[String]`, which contains one
    /// itself (E0229). For a template, `ty` is `template_ty`; the size of
    /// the arguments themselves isn't its concern. Boxes and vectors hold
    /// their contents on the heap, so they don't count.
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
            TyKind::Tuple(elems) => elems.clone(),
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
