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

use crate::fir::*;

/// Limits that no real program reaches. The growth check refuses programs
/// that need endlessly many instances, so passing one is a compiler bug;
/// without the limits it would show as running out of memory.
const MAX_INSTANCES: usize = 100_000;
const MAX_NESTING: u32 = 500;

/// The program without generic functions: every ordinary function, in the
/// same order, then the instances that they need, directly or through
/// other instances, in the order in which they are first called.
pub fn specialize(m: FirModule) -> FirModule {
    if !m.has_generics() {
        return m;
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
        sources,
        first_instance: fns.len(),
        instances: vec![],
        known: HashMap::new(),
        nesting: HashMap::new(),
    };
    for f in &mut fns {
        s.queue_calls(f);
    }
    while let Some((i, args)) = s.instances.get(fns.len() - s.first_instance) {
        let mut f = s.instance(*i, args.clone(), fns.len() - s.first_instance);
        s.queue_calls(&mut f);
        fns.push(f);
    }
    FirModule {
        fns,
        main,
        tcx: s.tcx,
    }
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
    /// The index of the first instance in the result.
    first_instance: usize,
    /// The instances asked for so far, by number: the index of the generic
    /// function and the type arguments. Also the work list: the ones that
    /// are made already come first.
    instances: Vec<(usize, Vec<Ty>)>,
    /// The number of each instance.
    known: HashMap<(usize, Vec<Ty>), usize>,
    /// The answers of `nesting`.
    nesting: HashMap<Ty, u32>,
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
    fn queue_calls(&mut self, f: &mut FirFn) {
        for bb in &mut f.blocks {
            if let Terminator::Call { callee, .. } = &mut bb.term
                && let Some((i, args)) = callee.function_mut()
            {
                *i = self.target(*i, std::mem::take(args));
            }
        }
        self.queue_generated_calls(f);
    }

    /// The place for calls that the backends add. Dropping, cloning,
    /// comparing or hashing a value will run functions of the program once
    /// a type can define those itself. Each such function that `f` can
    /// reach through its types has to be asked for here with `target`, and
    /// recorded in the module by type, so that the generated code can name
    /// it. Today that code calls only itself and the runtime.
    fn queue_generated_calls(&mut self, _f: &FirFn) {}

    /// The index in the result of function `i` of the generic program, or
    /// of its instance with the type arguments `args`.
    fn target(&mut self, i: usize, args: Vec<Ty>) -> usize {
        let name = match &self.sources[i] {
            Source::Ordinary(new) => {
                assert!(args.is_empty(), "type arguments for an ordinary function");
                return *new;
            }
            Source::Generic(f) => &f.name,
        };
        let key = (i, args);
        if let Some(n) = self.known.get(&key) {
            return self.first_instance + n;
        }
        let n = self.instances.len();
        if n >= MAX_INSTANCES {
            panic!(
                "the program needs more than {MAX_INSTANCES} copies of its generic functions, \
                 the last one of `{name}`; the growth check (E0242) should have refused it"
            );
        }
        let name = name.clone();
        for &arg in &key.1 {
            if self.nesting(arg) > MAX_NESTING {
                panic!(
                    "a type argument of `{name}` is nested more than {MAX_NESTING} levels deep: \
                     `{}`; the growth check (E0242) should have refused the program",
                    self.tcx.display(arg)
                );
            }
        }
        self.instances.push(key.clone());
        self.known.insert(key, n);
        self.first_instance + n
    }

    /// How deep the type `ty` is nested, as it is written: 0 for `int`, 2
    /// for `Vec[Box[int]]`. An argument is built from earlier ones, whose
    /// answers are known, so this never goes much deeper than one source
    /// type.
    fn nesting(&mut self, ty: Ty) -> u32 {
        if let Some(&n) = self.nesting.get(&ty) {
            return n;
        }
        let parts = match self.tcx.kind(ty) {
            TyKind::Tuple(elems) => elems.clone(),
            TyKind::Ref(_, inner) | TyKind::Box(inner) | TyKind::Vec(inner) | TyKind::Rc(inner) => {
                vec![*inner]
            }
            TyKind::Adt(id) => match &self.tcx.adt(*id).generic {
                Some((_, args)) => args.clone(),
                None => vec![],
            },
            TyKind::Int(_)
            | TyKind::Float(_)
            | TyKind::Bool
            | TyKind::Char
            | TyKind::Unit
            | TyKind::Param(_)
            | TyKind::String
            | TyKind::Never
            | TyKind::Error => vec![],
        };
        let inner = parts.into_iter().map(|t| self.nesting(t) + 1).max();
        let n = inner.unwrap_or(0);
        self.nesting.insert(ty, n);
        n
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
        let m = specialize(p.m.clone());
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
        let again = specialize(p.m);
        assert_eq!(format!("{:?}", again.fns), format!("{:?}", m.fns));
    }

    #[test]
    fn programs_without_generics_stay_as_they_are() {
        let mut p = Program::new();
        p.func("main", &[], &[Ty::I64], &[(1, &[])]);
        p.func("f", &[], &[], &[]);
        let blocks = p.m.fns[0].blocks.as_ptr();
        let m = specialize(p.m);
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
        let m = specialize(p.m);
        crate::validate(&m).unwrap();
        let drops = |f: &FirFn| f.blocks[0].stmts.len();
        assert_eq!(m.fns[1..].iter().map(drops).collect::<Vec<_>>(), [2, 4, 2]);
        // `Pair[()]` was first needed by its instance.
        assert_eq!(m.tcx.display(m.fns[3].local_ty(Local(2))), "Pair[()]");
    }

    #[test]
    #[should_panic(expected = "a type argument of `f` is nested more than 500 levels deep: `Vec[")]
    fn nesting_has_a_limit() {
        let mut p = Program::new();
        let (tp, t) = p.param("T", &[]);
        let vec_t = p.vec(t);
        p.func("f", &[tp], &[t], &[(0, &[vec_t])]);
        p.func("main", &[], &[], &[(0, &[Ty::I64])]);
        p.m.main = 1;
        specialize(p.m);
    }

    #[test]
    #[should_panic(expected = "the program needs more than 100000 copies of its generic functions")]
    fn the_number_of_instances_has_a_limit() {
        let mut p = Program::new();
        let (ap, a) = p.param("A", &[]);
        let (bp, b) = p.param("B", &[]);
        let (vec_a, vec_b) = (p.vec(a), p.vec(b));
        p.func("f", &[ap, bp], &[], &[(0, &[vec_a, b]), (0, &[a, vec_b])]);
        p.func("main", &[], &[], &[(0, &[Ty::I64, Ty::I64])]);
        p.m.main = 1;
        specialize(p.m);
    }
}
