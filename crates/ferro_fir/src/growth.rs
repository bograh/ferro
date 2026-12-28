//! The growth check: a generic function that calls itself with ever
//! larger types would need endlessly many copies (E0242), as in
//! `fn f[T](x: T) { f(vec[x]) }`.
//!
//! It is a question about how type parameters flow into each other, not
//! about the calls a program makes, so a function is refused even if
//! nothing calls it. `ferro_sema::endless` answers the same question for
//! types.
//!
//! A call of a trait's method on a type parameter can run the method of
//! any impl, and so can an operation like `==` or a drop, for the types
//! that define it themselves. Those are edges here, just as they are work
//! for `mono`.

mod flow;

use std::collections::{HashMap, HashSet};
use std::mem::{Discriminant, discriminant};

use ferro_diag::{Diagnostic, Diagnostics, Span};
use ferro_sema::TyCtor;

use crate::fir::*;
use crate::ops::ops_of;
use flow::{Edge, Step, endless_calls};

/// Reports each call that makes the instances of a function endless, once.
pub fn check(m: &FirModule, diags: &mut Diagnostics) {
    if !m.has_generics() {
        return;
    }
    let mut g = Graph {
        m,
        nodes: HashMap::new(),
        edges: vec![],
        children: vec![],
        known: HashSet::new(),
    };
    for (i, f) in m.fns.iter().enumerate() {
        if !f.generics.is_empty() {
            g.add_fn(i, f);
        }
    }
    let user_ops = Op::ALL.into_iter().filter(|&op| m.tcx.has_user_op(op));
    for op in user_ops {
        g.add_op(op);
    }
    g.add_impls();
    // A call can have several edges, and a match guard is lowered once for
    // each alternative of its pattern.
    let mut reported = HashSet::new();
    for call in endless_calls(&g.edges) {
        if reported.insert(call.span()) {
            diags.push(call.error(m));
        }
    }
}

/// A place where the program passes a type on.
#[derive(Clone, Copy)]
enum Call<'a> {
    /// A call of `callee`, whose parameter `param` is `arg`, or its use as
    /// a value. `what` says which.
    Fn {
        /// Where the call is.
        package: PackageId,
        span: Span,
        what: &'static str,
        callee: &'a FirFn,
        param: ParamId,
        arg: Ty,
    },
    /// An operation on a value of type `ty`.
    Op {
        package: PackageId,
        span: Span,
        op: Op,
        ty: Ty,
    },
}

impl Call<'_> {
    fn span(self) -> Span {
        match self {
            Call::Fn { span, .. } | Call::Op { span, .. } => span,
        }
    }

    fn error(self, m: &FirModule) -> Diagnostic {
        let (Call::Fn { package, .. } | Call::Op { package, .. }) = self;
        m.tcx.write_for(package);
        let grows = |ty| !matches!(m.tcx.kind(ty), TyKind::Param(_));
        let (msg, label) = match self {
            Call::Fn {
                what,
                callee,
                param,
                arg,
                ..
            } => {
                let (name, param) = (&callee.name, &m.tcx.param(param).name);
                let larger = match grows(arg) {
                    true => format!("`{}` here, and larger each time around", m.tcx.display(arg)),
                    // Something that this call leads to makes it larger.
                    false => "a larger type each time around".to_string(),
                };
                (
                    format!("this {what} of `{name}` needs endlessly many copies of it"),
                    format!("`{param}` of `{name}` is {larger}"),
                )
            }
            Call::Op { op, ty, .. } => {
                let bound = m.tcx.bound_name(op.bound());
                (
                    format!("this needs endlessly many copies of an impl of `{bound}`"),
                    format!(
                        "runs `{}` for a `{}`, and for larger types each time around",
                        op.method(),
                        m.tcx.display(ty)
                    ),
                )
            }
        };
        Diagnostic::error("E0242", msg)
            .primary(self.span(), label)
            .note("a generic function is compiled once for each type it is used with")
    }
}

/// A place that types flow into.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Node {
    /// A type parameter of the function with this index.
    Param(usize, ParamId),
    /// `Self` in a call of this method of a trait. The type decides which
    /// function runs.
    Method(TraitId, usize),
    /// A child of the type in a call of this method of a trait, for which
    /// the trait's own version runs.
    Default(TraitId, usize, Child),
    /// The type of a value that an operation is applied to.
    Op(Op),
    /// A type parameter of a template, to whose fields the operation is
    /// applied.
    Field(Op, ParamId),
    /// A part of the type that flows into the node with this number.
    Part(usize, Ty),
}

/// One of the types that a type is written with: the `T` in `Vec[T]`, or
/// the second argument of a `Result`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Child {
    of: Outer,
    index: usize,
}

/// The outermost part of a type.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Outer {
    Ctor(TyCtor),
    /// A type that can't have impls, such as a reference.
    Other(Discriminant<TyKind>),
}

struct Graph<'a> {
    m: &'a FirModule,
    nodes: HashMap<Node, usize>,
    edges: Vec<Edge<Child, Call<'a>>>,
    /// Every child in a type that flows somewhere, each once, with a type
    /// that has it.
    children: Vec<(Child, Ty)>,
    known: HashSet<Child>,
}

impl<'a> Graph<'a> {
    fn node(&mut self, n: Node) -> usize {
        let next = self.nodes.len();
        *self.nodes.entry(n).or_insert(next)
    }

    fn edge(&mut self, from: Node, to: Node, step: Step<Child>, call: Option<Call<'a>>) {
        let (from, to) = (self.node(from), self.node(to));
        self.edges.push(Edge {
            from,
            to,
            step,
            call,
        });
    }

    /// The calls and operations in the function `f`, which has index `i`.
    fn add_fn(&mut self, i: usize, f: &'a FirFn) {
        let m = self.m;
        let mut add = |(callee, args): (usize, &[Ty]), span, what| {
            let target = &m.fns[callee];
            for (&param, &arg) in target.generics.iter().zip(args) {
                let to = match target.trait_method {
                    Some((t, n)) => Node::Method(t, n),
                    None => Node::Param(callee, param),
                };
                let call = Call::Fn {
                    package: f.package,
                    span,
                    what,
                    callee: target,
                    param,
                    arg,
                };
                self.flow(&|p| Node::Param(i, p), arg, to, Some(call));
            }
        };
        for bb in &f.blocks {
            // A function used as a value needs a copy like one that is
            // called.
            for s in &bb.stmts {
                let StatementKind::Assign(_, rv) = &s.kind else {
                    continue;
                };
                if let Some(function) = rv.function() {
                    add(function, s.span, "use");
                }
                // The table has every method of the trait.
                if let Rvalue::Dyn(value, ty) = rv
                    && let Some(d) = m.tcx.dyn_inside(*ty)
                    && let Some(Bound::User(t)) = m.tcx.dyn_of(d)
                {
                    let held = m.tcx.deref_target(f.operand_ty(&m.tcx, value));
                    let held = held.expect("a pointer becomes a `dyn` type");
                    for method in &m.tcx.trait_def(t).methods {
                        add((method.func.0 as usize, &[held]), s.span, "use");
                    }
                }
            }
            if let Terminator::Call { callee, span, .. } = &bb.term
                && let Some(function) = callee.function()
            {
                add(function, *span, "call");
            }
        }
        for (op, ty, span) in ops_of(&m.tcx, f) {
            if m.tcx.has_user_op(op) {
                let call = Call::Op {
                    package: f.package,
                    span,
                    op,
                    ty,
                };
                self.flow(&|p| Node::Param(i, p), ty, Node::Op(op), Some(call));
            }
        }
    }

    /// The type `ty` flows into `to`. `param` gives the nodes of the
    /// parameters that it mentions.
    fn flow(&mut self, param: &impl Fn(ParamId) -> Node, ty: Ty, to: Node, call: Option<Call<'a>>) {
        let tcx = &self.m.tcx;
        if let TyKind::Param(p) = tcx.kind(ty) {
            self.edge(param(*p), to, Step::Same, call);
            return;
        }
        // The parts are nodes of their own, because a type can mention one
        // very often. An edge out of a parameter counts as growing, and
        // those between the parts of the type continue it.
        let base = self.node(to);
        let mut seen = HashSet::new();
        let mut todo = vec![(ty, to)];
        while let Some((ty, to)) = todo.pop() {
            let kind = tcx.kind(ty);
            let of = match tcx.ctor(ty) {
                Some(ctor) => Outer::Ctor(ctor),
                None => Outer::Other(discriminant(kind)),
            };
            for (index, &part) in tcx.parts(kind).iter().enumerate() {
                if !tcx.has_param(part) {
                    continue;
                }
                let by = Child { of, index };
                if self.known.insert(by) {
                    self.children.push((by, ty));
                }
                if let TyKind::Param(p) = tcx.kind(part) {
                    self.edge(param(*p), to, Step::Wrap { by, grows: true }, call);
                    continue;
                }
                let node = Node::Part(base, part);
                self.edge(node, to, Step::Wrap { by, grows: false }, None);
                if seen.insert(part) {
                    todo.push((part, node));
                }
            }
        }
    }

    /// What `op`, which some type of the program defines, runs for each
    /// type.
    fn add_op(&mut self, op: Op) {
        let tcx = &self.m.tcx;
        for t in tcx.templates() {
            for ty in t.kind.all_field_tys() {
                self.flow(&|p| Node::Field(op, p), ty, Node::Op(op), None);
            }
        }
        for (child, sample) in self.children.clone() {
            let user = match child.of {
                Outer::Ctor(ctor) => tcx.impl_for(op.bound(), ctor),
                Outer::Other(_) => None,
            };
            let user = user.and_then(|id| Some((id, tcx.impl_def(id).methods[0]?)));
            if let Some((id, f)) = user {
                let param = tcx.impl_param(id, child.index);
                let to = Node::Param(f.0 as usize, param);
                self.edge(Node::Op(op), to, Step::Unwrap(child), None);
                // The parts of a value are dropped after its `drop`.
                if op != Op::Drop {
                    continue;
                }
            }
            let to = match child.of {
                Outer::Ctor(TyCtor::Template(t)) => {
                    Node::Field(op, tcx.template(t).params[child.index])
                }
                Outer::Ctor(_) | Outer::Other(_) => {
                    let part = tcx.parts(tcx.kind(sample))[child.index];
                    if !tcx.op_parts(op, sample).contains(&part) {
                        continue;
                    }
                    Node::Op(op)
                }
            };
            self.edge(Node::Op(op), to, Step::Unwrap(child), None);
        }
    }

    /// The functions that the calls of the traits' methods run.
    fn add_impls(&mut self) {
        let tcx = &self.m.tcx;
        for (t, def) in tcx.traits() {
            for (n, method) in def.methods.iter().enumerate() {
                let call = Node::Method(t, n);
                if !self.nodes.contains_key(&call) {
                    continue;
                }
                for (child, _) in self.children.clone() {
                    let Outer::Ctor(ctor) = child.of else {
                        continue;
                    };
                    let Some(id) = tcx.impl_for(Bound::User(t), ctor) else {
                        continue;
                    };
                    if let Some(f) = tcx.impl_def(id).methods[n] {
                        let param = tcx.impl_param(id, child.index);
                        let to = Node::Param(f.0 as usize, param);
                        self.edge(call, to, Step::Unwrap(child), None);
                        continue;
                    }
                    // `Self` is the same type, but only this impl uses the
                    // trait's version. So make sure that it is this one.
                    let inside = Node::Default(t, n, child);
                    let this = Node::Param(method.func.0 as usize, def.self_param);
                    self.edge(call, inside, Step::Unwrap(child), None);
                    let back = Step::Wrap {
                        by: child,
                        grows: true,
                    };
                    self.edge(inside, this, back, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ferro_sema::{AdtKind, AdtTemplate, FieldDef, TemplateId};
    use ferro_syntax::Symbol;

    use super::*;
    use crate::mono::tests::{Program, add_impl};

    /// The offset of each call that is reported.
    fn reported(p: &Program) -> Vec<u32> {
        crate::validate(&p.m).unwrap();
        let mut diags = Diagnostics::new();
        check(&p.m, &mut diags);
        let spans = diags.iter().map(|d| {
            assert_eq!(d.code, "E0242");
            d.primary_span().unwrap().lo
        });
        spans.collect()
    }

    #[test]
    fn a_function_that_calls_itself() {
        // Never called, and still an error. `main` has call 0.
        let mut p = Program::new();
        let (tp, t) = p.param("T", &[]);
        let vec_t = p.vec(t);
        p.func("main", &[], &[], &[(0, &[])]);
        p.func(
            "f",
            &[tp],
            &[],
            &[(1, &[t]), (1, &[Ty::I64]), (1, &[vec_t])],
        );
        assert_eq!(reported(&p), [3]);
        let mut diags = Diagnostics::new();
        check(&p.m, &mut diags);
        let d = &diags.into_vec()[0];
        assert_eq!(
            d.message,
            "this call of `f` needs endlessly many copies of it"
        );
        assert_eq!(
            d.labels[0].message,
            "`T` of `f` is `Vec[T]` here, and larger each time around"
        );
    }

    #[test]
    fn a_cycle_of_two() {
        // `f[T]` calls `g[T, Vec[T]]`, and `g[A, B]` calls `f`.
        let program = |back: fn(Ty, Ty) -> Ty| {
            let mut p = Program::new();
            let (tp, t) = p.param("T", &[]);
            let (ap, a) = p.param("A", &[]);
            let (bp, b) = p.param("B", &[]);
            let vec_t = p.vec(t);
            p.func("main", &[], &[], &[]);
            p.func("f", &[tp], &[], &[(2, &[t, vec_t])]);
            p.func("g", &[ap, bp], &[], &[(1, &[back(a, b)])]);
            p
        };
        // The vector goes back to `f`, or stays behind.
        assert_eq!(reported(&program(|_, b| b)), [0]);
        assert_eq!(reported(&program(|a, _| a)), []);
        assert_eq!(reported(&program(|_, _| Ty::STRING)), []);
    }

    #[test]
    fn methods_share_the_parameters_of_their_impl() {
        // In `impl[T] S[T]`, `a` calls `b` with `Vec[T]`, which is fine
        // unless `b` calls `a`.
        let program = |back: usize| {
            let mut p = Program::new();
            let (tp, t) = p.param("T", &[]);
            let vec_t = p.vec(t);
            p.func("main", &[], &[], &[]);
            p.func("S.a", &[tp], &[], &[(2, &[vec_t])]);
            p.func("S.b", &[tp], &[], &[(back, &[t])]);
            p
        };
        assert_eq!(reported(&program(2)), []);
        assert_eq!(reported(&program(1)), [0]);
    }

    #[test]
    fn a_call_is_reported_once() {
        // `f[A, B]` calls `f[Vec[A], Vec[B]]`, twice with one span: a match
        // guard is lowered once per alternative.
        let mut p = Program::new();
        let (ap, a) = p.param("A", &[]);
        let (bp, b) = p.param("B", &[]);
        let (vec_a, vec_b) = (p.vec(a), p.vec(b));
        let args = [vec_a, vec_b];
        p.func("main", &[], &[], &[]);
        p.func("f", &[ap, bp], &[], &[(1, &args), (1, &args)]);
        if let Terminator::Call { span, .. } = &mut p.m.fns[1].blocks[1].term {
            *span = Span::new(0, 1);
        }
        assert_eq!(reported(&p), [0]);
    }
    /// Adds the drop of a value of type `ty` to function `f`, as call `n`.
    fn add_drop(p: &mut Program, f: usize, ty: Ty, n: u32) {
        let f = &mut p.m.fns[f];
        f.locals.push(LocalDecl { ty, name: None });
        f.blocks[0].stmts.push(Statement {
            kind: StatementKind::Drop {
                place: Place::local(Local(f.locals.len() as u32 - 1)),
                flag: None,
            },
            span: Span::new(n, n + 1),
        });
    }

    #[test]
    fn a_drop_that_drops_larger_values() {
        // `type D[Q] struct { x: Q }`, and `impl[T] Drop for D[T]`, whose
        // `drop` drops a value of the type that `inner` gives, on lines
        // with the numbers 10 and up.
        let program = |inner: fn(&mut Program, TemplateId, Ty) -> Ty| {
            let mut p = Program::new();
            let (qp, q) = p.param("Q", &[]);
            let (tp, t) = p.param("T", &[]);
            let d = p.m.tcx.add_template(AdtTemplate {
                name: "D".into(),
                span: Span::default(),
                home: None,
                params: vec![qp],
                kind: AdtKind::Struct(vec![FieldDef {
                    name: "x".into(),
                    sym: Symbol(0),
                    ty: q,
                    public: true,
                }]),
                builtin: None,
            });
            let d_t = p.m.tcx.instance(d, vec![t]);
            p.func("main", &[], &[], &[]);
            p.func("D.drop", &[tp], &[], &[]);
            add_impl(&mut p, Bound::Drop, &[tp], d_t, Some(1));
            let ty = inner(&mut p, d, t);
            add_drop(&mut p, 1, ty, 10);
            p
        };
        assert_eq!(reported(&program(|_, _, t| t)), []);
        assert_eq!(reported(&program(|p, _, t| p.vec(t))), []);
        // `D[T]` itself: that never ends, but needs one function.
        assert_eq!(
            reported(&program(|p, d, t| p.m.tcx.instance(d, vec![t]))),
            []
        );
        let larger = |p: &mut Program, d, t| {
            let vec_t = p.vec(t);
            p.m.tcx.instance(d, vec![vec_t])
        };
        assert_eq!(reported(&program(larger)), [10]);
        // Inside other values too, by way of a field.
        let hidden = |p: &mut Program, d, t| {
            let vec_t = p.vec(t);
            let d_vec = p.m.tcx.instance(d, vec![vec_t]);
            let opt = p.m.tcx.option(d_vec);
            p.m.tcx.intern(TyKind::Box(opt))
        };
        assert_eq!(reported(&program(hidden)), [10]);
        // The last handle to a value drops it.
        let shared = |p: &mut Program, d, t| {
            let vec_t = p.vec(t);
            let d_vec = p.m.tcx.instance(d, vec![vec_t]);
            p.m.tcx.intern(TyKind::Rc(d_vec))
        };
        assert_eq!(reported(&program(shared)), [10]);
    }
}
