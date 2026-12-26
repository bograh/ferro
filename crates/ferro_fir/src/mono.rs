//! Specialization: replaces generic functions by one copy per combination
//! of type arguments, so that the backends never see a type parameter.
//!
//! It runs on finished FIR, after borrow checking and drop elaboration.
//! The generic body was checked for every type at once, with a parameter
//! treated as a type that must be moved and dropped. So nothing is checked
//! or decided again here: an instance is the same code with other types,
//! and two things about it can look odd.
//!
//! - Values of a type that is Copy are still moved (`Operand::Move`), and
//!   `==` reads its operands where they are. Both are right for any type.
//! - A drop of a type that turned out not to need one would have no glue
//!   to call, so it is removed. Its drop flag stays, unused.

use std::collections::HashMap;

use ferro_diag::{Diagnostic, Span};

use crate::fir::*;

/// Limits that no real program reaches. The growth check refuses programs
/// that need endlessly many instances, but type arguments can multiply: if
/// each of 30 functions calls the next one with two different types, the
/// last one has a billion instances.
const MAX_COPIES: usize = 10_000;
const MAX_INSTANCES: usize = 100_000;

/// The program without generic functions: every ordinary function, in the
/// same order, then the instances that they need, directly or through
/// other instances, in the order in which they are first called. E0242 if
/// there are too many of them.
pub fn specialize(m: FirModule) -> Result<FirModule, Box<Diagnostic>> {
    if !m.has_generics() {
        return Ok(m);
    }
    let mut fns = vec![];
    let sources: Vec<Source> = m
        .fns
        .into_iter()
        .map(|f| {
            if f.generics.is_empty() {
                fns.push(f);
                Source::Ordinary(fns.len() - 1)
            } else {
                Source::Generic(f)
            }
        })
        .collect();
    let Source::Ordinary(main) = sources[m.main] else {
        panic!("`main` has type parameters");
    };
    let mut s = Specializer {
        tcx: m.tcx,
        copies: vec![0; sources.len()],
        sources,
        first_instance: fns.len(),
        instances: vec![],
        known: HashMap::new(),
    };
    for f in &mut fns {
        s.queue_calls(f)?;
    }
    while let Some((i, args)) = s.instances.get(fns.len() - s.first_instance) {
        let mut f = s.instance(*i, args.clone(), fns.len() - s.first_instance);
        if let Some(d) = s.tcx.too_many_types() {
            return Err(Box::new(d));
        }
        s.queue_calls(&mut f)?;
        fns.push(f);
    }
    Ok(FirModule {
        fns,
        main,
        tcx: s.tcx,
    })
}

/// What a function of the generic program becomes.
enum Source {
    /// The function with this index, unchanged but for its calls.
    Ordinary(usize),
    /// Any number of instances.
    Generic(FirFn),
}

struct Specializer {
    tcx: TyCtx,
    /// By index in the generic program.
    sources: Vec<Source>,
    /// How many instances of each source were asked for.
    copies: Vec<usize>,
    /// The index of the first instance in the result.
    first_instance: usize,
    /// The instances asked for so far, by number: the index of the generic
    /// function and the type arguments. Also the work list: the ones that
    /// are made already come first.
    instances: Vec<(usize, Vec<Ty>)>,
    /// The number of each instance.
    known: HashMap<(usize, Vec<Ty>), usize>,
}

impl Specializer {
    /// Makes instance `n`: generic function `i` with the type arguments
    /// `args`. Its calls still refer to the generic program.
    fn instance(&mut self, i: usize, args: Vec<Ty>, n: usize) -> FirFn {
        let Source::Generic(f) = &self.sources[i] else {
            unreachable!("an instance of an ordinary function");
        };
        let mut f = f.clone();
        assert_eq!(
            f.generics.len(),
            args.len(),
            "type arguments of `{}`",
            f.name
        );
        let map: HashMap<ParamId, Ty> = f.generics.drain(..).zip(args.iter().copied()).collect();
        // A function uses few types, but each many times.
        let mut done: HashMap<Ty, Ty> = HashMap::new();
        for_each_ty(&mut f, |ty| {
            if self.tcx.has_param(*ty) {
                *ty = *done.entry(*ty).or_insert_with(|| self.tcx.subst(*ty, &map));
            }
        });
        remove_needless_drops(&self.tcx, &mut f);
        let base = f.name.rsplit('.').next().unwrap_or_default();
        f.symbol = format!("g{n}_{base}");
        f.type_args = args;
        f
    }

    /// Points the calls in `f`, whose types have no parameters, at the
    /// functions of the result, and asks for the instances among them.
    fn queue_calls(&mut self, f: &mut FirFn) -> Result<(), Box<Diagnostic>> {
        for bb in &mut f.blocks {
            if let Terminator::Call { callee, span, .. } = &mut bb.term
                && let Some((i, args)) = callee.function_mut()
            {
                *i = self.target(*i, std::mem::take(args), *span)?;
            }
        }
        self.queue_generated_calls(f);
        Ok(())
    }

    /// The place for calls that the backends add. Dropping, cloning,
    /// comparing or hashing a value will run functions of the program once
    /// a type can define those itself. Each such function that `f` can
    /// reach through its types has to be asked for here with `target`, and
    /// recorded in the module by type, so that the generated code can name
    /// it. Today that code calls only itself and the runtime.
    fn queue_generated_calls(&mut self, _f: &FirFn) {}

    /// The index in the result of function `i` of the generic program, or
    /// of its instance with the type arguments `args`, for the call at
    /// `span`.
    fn target(&mut self, i: usize, args: Vec<Ty>, span: Span) -> Result<usize, Box<Diagnostic>> {
        let name = match &self.sources[i] {
            Source::Ordinary(new) => {
                assert!(args.is_empty(), "type arguments for an ordinary function");
                return Ok(*new);
            }
            Source::Generic(f) => &f.name,
        };
        let key = (i, args);
        if let Some(n) = self.known.get(&key) {
            return Ok(self.first_instance + n);
        }
        let n = self.instances.len();
        self.copies[i] += 1;
        let msg = if self.copies[i] > MAX_COPIES {
            format!("the program needs more than {MAX_COPIES} copies of `{name}`")
        } else if n >= MAX_INSTANCES {
            format!("the program needs more than {MAX_INSTANCES} copies of its generic functions")
        } else {
            self.instances.push(key.clone());
            self.known.insert(key, n);
            return Ok(self.first_instance + n);
        };
        let label = format!("this call of `{name}` is one with too many different types");
        Err(Box::new(
            Diagnostic::error("E0242", msg)
                .primary(span, label)
                .note("a generic function is compiled once for each type it is used with")
                .hint("call it with fewer different types"),
        ))
    }
}

/// Removes the drops of values that don't need one.
fn remove_needless_drops(tcx: &TyCtx, f: &mut FirFn) {
    let mut blocks = std::mem::take(&mut f.blocks);
    for bb in &mut blocks {
        bb.stmts.retain(|s| match &s.kind {
            StatementKind::Drop { place, .. } => tcx.needs_drop(f.place_ty(tcx, place)),
            StatementKind::Assign(..) | StatementKind::Consume(_) => true,
        });
    }
    f.blocks = blocks;
}

/// Calls `g` on every type written in `f`. The type of anything else
/// follows from these.
fn for_each_ty(f: &mut FirFn, mut g: impl FnMut(&mut Ty)) {
    g(&mut f.ret_ty);
    for l in &mut f.locals {
        g(&mut l.ty);
    }
    for bb in &mut f.blocks {
        for s in &mut bb.stmts {
            match &mut s.kind {
                StatementKind::Assign(_, rv) => rvalue_tys(rv, &mut g),
                StatementKind::Consume(_) | StatementKind::Drop { .. } => {}
            }
        }
        match &mut bb.term {
            Terminator::Branch { cond, .. } => operand_ty(cond, &mut g),
            Terminator::Call { callee, args, .. } => {
                if let Some((_, type_args)) = callee.function_mut() {
                    type_args.iter_mut().for_each(&mut g);
                }
                for a in args {
                    operand_ty(a, &mut g);
                }
            }
            Terminator::Goto(_) | Terminator::Return | Terminator::Unreachable => {}
        }
    }
}

fn rvalue_tys(rv: &mut Rvalue, g: &mut impl FnMut(&mut Ty)) {
    match rv {
        Rvalue::Use(a) | Rvalue::Unary(_, a) | Rvalue::BoxNew(a) | Rvalue::BoxInner(a) => {
            operand_ty(a, g)
        }
        Rvalue::Binary(_, a, b) => {
            operand_ty(a, g);
            operand_ty(b, g);
        }
        Rvalue::Cast(a, ty) => {
            operand_ty(a, g);
            g(ty);
        }
        Rvalue::Aggregate(ty, ops) | Rvalue::Variant(ty, _, ops) | Rvalue::Vec(ty, ops) => {
            g(ty);
            for a in ops {
                operand_ty(a, g);
            }
        }
        Rvalue::Ref(..) | Rvalue::Discriminant(_) | Rvalue::Clone(_) | Rvalue::Str(_) => {}
    }
}

fn operand_ty(op: &mut Operand, g: &mut impl FnMut(&mut Ty)) {
    match op {
        Operand::Copy(_) | Operand::Move(_) => {}
        Operand::Const(_, ty) => g(ty),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use ferro_diag::Span;
    use ferro_sema::{AdtKind, AdtTemplate, FieldDef, ParamDef};
    use ferro_syntax::Symbol;

    use super::*;

    /// Builds modules of functions that only call each other.
    pub(crate) struct Program {
        pub(crate) m: FirModule,
        calls: u32,
    }

    impl Program {
        pub(crate) fn new() -> Program {
            Program {
                m: FirModule {
                    fns: vec![],
                    main: 0,
                    tcx: TyCtx::new(),
                },
                calls: 0,
            }
        }

        pub(crate) fn param(&mut self, name: &str, bounds: &[Bound]) -> (ParamId, Ty) {
            let p = self.m.tcx.add_param(ParamDef {
                name: name.into(),
                span: Span::default(),
                bounds: bounds.to_vec(),
            });
            (p, self.m.tcx.param_ty(p))
        }

        pub(crate) fn vec(&mut self, ty: Ty) -> Ty {
            self.m.tcx.intern(TyKind::Vec(ty))
        }

        /// A function without parameters that returns `()`, with the other
        /// locals `locals`. It makes the calls `calls`, one after the
        /// other: the `n`th call of the program has the span `n..n + 1`.
        pub(crate) fn func(
            &mut self,
            name: &str,
            generics: &[ParamId],
            locals: &[Ty],
            calls: &[(usize, &[Ty])],
        ) {
            let mut blocks = vec![];
            for (i, (callee, args)) in calls.iter().enumerate() {
                blocks.push(BasicBlock {
                    stmts: vec![],
                    term: Terminator::Call {
                        callee: Callee::Fn(*callee, args.to_vec()),
                        args: vec![],
                        dest: Place::local(Local(0)),
                        target: Some(BlockId(i as u32 + 1)),
                        span: Span::new(self.calls, self.calls + 1),
                    },
                });
                self.calls += 1;
            }
            blocks.push(BasicBlock {
                stmts: vec![],
                term: Terminator::Return,
            });
            let base = name.rsplit('.').next().unwrap();
            self.m.fns.push(FirFn {
                name: name.into(),
                symbol: format!("f_{base}"),
                generics: generics.to_vec(),
                type_args: vec![],
                param_count: 0,
                ret_ty: Ty::UNIT,
                locals: [Ty::UNIT]
                    .iter()
                    .chain(locals)
                    .map(|&ty| LocalDecl { ty, name: None })
                    .collect(),
                blocks,
            });
        }
    }

    /// Each function: its symbol, its full name and the symbols of the
    /// functions it calls.
    fn summary(m: &FirModule) -> Vec<String> {
        let line = |f: &FirFn| {
            let calls = f.blocks.iter().filter_map(|bb| match &bb.term {
                Terminator::Call { callee, .. } => {
                    let (i, args) = callee.function()?;
                    assert!(args.is_empty());
                    Some(m.fns[i].symbol.as_str())
                }
                _ => None,
            });
            let calls: Vec<&str> = calls.collect();
            format!("{} {}: {}", f.symbol, f.full_name(&m.tcx), calls.join(" "))
        };
        m.fns.iter().map(line).collect()
    }

    #[test]
    fn instances_follow_the_ordinary_functions_in_call_order() {
        let mut p = Program::new();
        let (tp, t) = p.param("T", &[]);
        let (ap, a) = p.param("A", &[]);
        let (bp, b) = p.param("B", &[]);
        let (up, _) = p.param("U", &[]);
        let vec_a = p.vec(a);
        let vec_int = p.vec(Ty::I64);
        // Ordinary and generic functions take turns in the source.
        p.func("id", &[tp], &[t], &[]);
        p.func("unused", &[up], &[], &[(0, &[Ty::BOOL])]);
        p.func(
            "Pair.both",
            &[ap, bp],
            &[a, b, vec_a],
            &[(0, &[vec_a]), (4, &[]), (2, &[b, a]), (2, &[a, b])],
        );
        p.func(
            "main",
            &[],
            &[],
            &[
                (2, &[Ty::I64, Ty::STRING]),
                (0, &[Ty::UNIT]),
                (0, &[vec_int]),
            ],
        );
        p.func("lone", &[], &[], &[(0, &[Ty::STRING])]);
        p.m.main = 3;
        crate::validate(&p.m).unwrap();
        let m = specialize(p.m.clone()).unwrap();
        crate::validate(&m).unwrap();
        assert_eq!(m.fns[m.main].name, "main");
        assert_eq!(
            summary(&m),
            [
                "f_main main: g0_both g1_id g2_id",
                "f_lone lone: g3_id",
                "g0_both Pair.both[i64, String]: g2_id f_lone g4_both g0_both",
                "g1_id id[()]: ",
                "g2_id id[Vec[i64]]: ",
                "g3_id id[String]: ",
                "g4_both Pair.both[String, i64]: g5_id f_lone g0_both g4_both",
                "g5_id id[Vec[String]]: ",
            ]
        );
        assert_eq!(m.fns[2].local_ty(Local(3)), vec_int);
        assert!(m.fns.iter().all(|f| f.generics.is_empty()));
        // The same program always gives the same result.
        let again = specialize(p.m).unwrap();
        assert_eq!(format!("{:?}", again.fns), format!("{:?}", m.fns));
    }

    #[test]
    fn programs_without_generics_stay_as_they_are() {
        let mut p = Program::new();
        p.func("main", &[], &[Ty::I64], &[(1, &[])]);
        p.func("f", &[], &[], &[]);
        let blocks = p.m.fns[0].blocks.as_ptr();
        let m = specialize(p.m).unwrap();
        assert_eq!(m.fns[0].blocks.as_ptr(), blocks);
        assert_eq!(summary(&m), ["f_main main: f_f", "f_f f: "]);
    }

    #[test]
    fn needless_drops_are_removed() {
        // `type Pair[Q] struct { a: Q, b: Box[Q] }`; the drops are of
        // `_1: T`, `_2.a`, `_2.b` and `_2` with `_2: Pair[T]`.
        let mut p = Program::new();
        let (qp, q) = p.param("Q", &[]);
        let (tp, t) = p.param("T", &[]);
        let box_q = p.m.tcx.intern(TyKind::Box(q));
        let field = |name: &str, ty| FieldDef {
            name: name.into(),
            sym: Symbol(0),
            ty,
        };
        let pair = p.m.tcx.add_template(AdtTemplate {
            name: "Pair".into(),
            span: Span::default(),
            params: vec![qp],
            kind: AdtKind::Struct(vec![field("a", q), field("b", box_q)]),
            builtin: None,
        });
        let pair_t = p.m.tcx.instance(pair, vec![t]);
        p.func("f", &[tp], &[t, pair_t, Ty::BOOL], &[]);
        p.func(
            "main",
            &[],
            &[],
            &[(0, &[Ty::I64]), (0, &[Ty::STRING]), (0, &[Ty::UNIT])],
        );
        p.m.main = 1;
        let whole = |l| Place::local(Local(l));
        let places = [
            whole(1),
            whole(2).project(Proj::Field(0)),
            whole(2).project(Proj::Field(1)),
            whole(2),
        ];
        p.m.fns[0].blocks[0].stmts = places
            .map(|place| Statement {
                kind: StatementKind::Drop {
                    place,
                    flag: Some(Local(3)),
                },
                span: Span::default(),
            })
            .into();
        crate::validate(&p.m).unwrap();
        let m = specialize(p.m).unwrap();
        crate::validate(&m).unwrap();
        let drops = |f: &FirFn| f.blocks[0].stmts.len();
        assert_eq!(m.fns[1..].iter().map(drops).collect::<Vec<_>>(), [2, 4, 2]);
        // `Pair[()]` was first needed by its instance.
        assert_eq!(m.tcx.display(m.fns[3].local_ty(Local(2))), "Pair[()]");
    }

    /// The message of the error for a program that needs too many copies,
    /// and the call that it is reported at.
    fn refused(p: Program) -> (String, u32) {
        let Err(d) = specialize(p.m) else {
            panic!("not too many copies");
        };
        assert_eq!(d.code, "E0242");
        (d.message.clone(), d.primary_span().unwrap().lo)
    }

    #[test]
    fn the_number_of_copies_has_a_limit() {
        // Each function calls the next one with two types. Call 0 is in
        // `main`; `f14` is the first with more than 10000 copies.
        let mut p = Program::new();
        p.func("main", &[], &[], &[(1, &[Ty::I64])]);
        for i in 1..=20 {
            let (tp, t) = p.param("T", &[]);
            let (vec_t, opt_t) = (p.vec(t), p.m.tcx.option(t));
            let name = format!("f{}", i - 1);
            p.func(&name, &[tp], &[], &[(i + 1, &[vec_t]), (i + 1, &[opt_t])]);
        }
        let (tp, _) = p.param("T", &[]);
        p.func("f20", &[tp], &[], &[]);
        crate::validate(&p.m).unwrap();
        let (msg, call) = refused(p);
        assert_eq!(msg, "the program needs more than 10000 copies of `f14`");
        assert!(call == 27 || call == 28, "{call}");
    }

    #[test]
    fn the_number_of_instances_has_a_limit() {
        // 20 functions with 8192 copies each.
        let mut p = Program::new();
        p.func("main", &[], &[], &[(1, &[Ty::I64])]);
        for i in 1..=13 {
            let (tp, t) = p.param("T", &[]);
            let (vec_t, opt_t) = (p.vec(t), p.m.tcx.option(t));
            p.func("f", &[tp], &[], &[(i + 1, &[vec_t]), (i + 1, &[opt_t])]);
        }
        for i in 14..34 {
            let (tp, t) = p.param("T", &[]);
            let next = [t];
            let calls: &[(usize, &[Ty])] = if i < 33 { &[(i + 1, &next)] } else { &[] };
            p.func("g", &[tp], &[], calls);
        }
        let (msg, _) = refused(p);
        assert_eq!(
            msg,
            "the program needs more than 100000 copies of its generic functions"
        );
    }

    #[test]
    fn deeply_nested_types() {
        // Each function wraps the type once more. That is a lot of types,
        // but not too many.
        let n = 3000;
        let mut p = Program::new();
        p.func("main", &[], &[], &[(1, &[Ty::I64])]);
        for i in 1..=n {
            let (tp, t) = p.param("T", &[]);
            let vec_t = p.vec(t);
            p.func("f", &[tp], &[], &[(i + 1, &[vec_t])]);
        }
        let (tp, t) = p.param("T", &[]);
        p.func("f", &[tp], &[t], &[]);
        let m = specialize(p.m).unwrap();
        crate::validate(&m).unwrap();
        assert_eq!(m.fns.len(), n + 2);
    }
}
