//! Specialization: replaces generic functions by one copy per combination
//! of type arguments, so that the backends never see a type parameter. A
//! call of a trait's method becomes a call of the one that the impl for
//! the type has.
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
use ferro_sema::OpImpl;

use crate::fir::*;
use crate::ops::ops_of;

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
    let user_ops: Vec<Op> = Op::ALL
        .into_iter()
        .filter(|&op| m.tcx.has_user_op(op))
        .collect();
    if !m.has_generics() && user_ops.is_empty() {
        return Ok(m);
    }
    let dyn_sigs = dyn_sigs(&m);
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
    // Where the program can start: `main` and the tests.
    let start = |f: usize| match sources[f] {
        Source::Ordinary(i) => i,
        Source::Generic(_) => panic!("`main` or a test has type parameters"),
    };
    let main = m.main.map(start);
    let tests = m.tests.into_iter().map(start).collect();
    let mut s = Specializer {
        tcx: m.tcx,
        copies: vec![0; sources.len()],
        sources,
        first_instance: fns.len(),
        instances: vec![],
        known: HashMap::new(),
        user_ops,
        ops: HashMap::new(),
        dyn_fns: HashMap::new(),
        dyn_sigs,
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
        tests,
        tcx: s.tcx,
        ops: s.ops,
        dyn_fns: s.dyn_fns,
        dyn_sigs: s.dyn_sigs,
    })
}

/// The signatures of the methods of every trait with a `dyn` type. They
/// don't mention `Self`, so they are the same for every type.
fn dyn_sigs(m: &FirModule) -> HashMap<TraitId, Vec<DynSig>> {
    let mut sigs = HashMap::new();
    for ty in m.tcx.all() {
        let Some(Bound::User(t)) = m.tcx.dyn_of(ty) else {
            continue;
        };
        let methods = m.tcx.trait_def(t).methods.iter().map(|method| {
            let f = &m.fns[method.func.0 as usize];
            let receiver = m.tcx.pointee(f.locals[1].ty);
            DynSig {
                mutable: receiver.expect("a method takes a reference").1,
                params: f.locals[2..=f.param_count].iter().map(|l| l.ty).collect(),
                ret: f.ret_ty,
            }
        });
        sigs.insert(t, methods.collect());
    }
    sigs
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
    /// The operations that some type of the program defines.
    user_ops: Vec<Op>,
    /// See `FirModule::ops`.
    ops: HashMap<(Op, Ty), Option<usize>>,
    /// See `FirModule`.
    dyn_fns: HashMap<(TraitId, Ty), Vec<usize>>,
    dyn_sigs: HashMap<TraitId, Vec<DynSig>>,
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

    /// Points the calls in `f`, whose types have no parameters, and the
    /// functions it uses as values at the functions of the result, and
    /// asks for the instances among them.
    fn queue_calls(&mut self, f: &mut FirFn) -> Result<(), Box<Diagnostic>> {
        for (op, ty, span) in ops_of(&self.tcx, f) {
            self.queue_op(op, ty, span)?;
        }
        for bb in &mut f.blocks {
            for s in &mut bb.stmts {
                let StatementKind::Assign(_, rv) = &mut s.kind else {
                    continue;
                };
                if let Some((func, args)) = rv.function_mut() {
                    *func = self.target(*func, std::mem::take(args), s.span)?;
                }
                if let Rvalue::Dyn(value, ty) = rv {
                    let held = operand_type(&self.tcx, &f.locals, value);
                    self.queue_dyn(held, *ty, s.span)?;
                }
            }
            let Terminator::Call { callee, span, .. } = &mut bb.term else {
                continue;
            };
            match callee {
                Callee::Fn(i, args) => match self.dyn_method(*i, args) {
                    Some((t, n)) => *callee = Callee::Dyn(t, n),
                    None => *i = self.target(*i, std::mem::take(args), *span)?,
                },
                // What a goroutine calls has a value receiver, and no
                // `dyn` value can be moved.
                Callee::Go(GoFn::Fn(i, args)) => {
                    *i = self.target(*i, std::mem::take(args), *span)?
                }
                Callee::Dyn(..) => unreachable!("made here, once for each call"),
                Callee::Op(op, ty) => {
                    if let Some(&Some(i)) = self.ops.get(&(*op, *ty)) {
                        *callee = Callee::Fn(i, vec![]);
                    }
                }
                Callee::Value(_)
                | Callee::Print { .. }
                | Callee::Format { .. }
                | Callee::Panic { .. }
                | Callee::MemSwap
                | Callee::MemReplace
                | Callee::MemTake
                | Callee::String(_)
                | Callee::Vec(_)
                | Callee::VecFn(_)
                | Callee::Rc(_)
                | Callee::ChanNew
                | Callee::Chan(..)
                | Callee::Mutex(..)
                | Callee::Select { .. }
                | Callee::ReadLine
                | Callee::ReadFile
                | Callee::Go(GoFn::Value)
                | Callee::TaskJoin
                | Callee::Time(_)
                | Callee::Process(_) => {}
            }
        }
        Ok(())
    }

    /// The method that a call of function `i` of the generic program is, if
    /// it is on a value of a `dyn` type.
    fn dyn_method(&self, i: usize, args: &[Ty]) -> Option<(TraitId, usize)> {
        let Source::Generic(f) = &self.sources[i] else {
            return None;
        };
        let method = f.trait_method?;
        self.tcx.dyn_of(args[0]).map(|_| method)
    }

    /// Asks for the functions in the table that `pointer`, a box, an `Rc` or
    /// a reference, gets when it becomes a `ty`.
    fn queue_dyn(&mut self, pointer: Ty, ty: Ty, span: Span) -> Result<(), Box<Diagnostic>> {
        let held = self.tcx.deref_target(pointer);
        let held = held.expect("a pointer becomes a `dyn` type");
        let bound = self.tcx.dyn_inside(ty).and_then(|d| self.tcx.dyn_of(d));
        let Some(Bound::User(t)) = bound else {
            return Ok(());
        };
        if self.dyn_fns.contains_key(&(t, held)) {
            return Ok(());
        }
        let methods = self.tcx.trait_def(t).methods.clone();
        let mut fns = vec![];
        for method in methods {
            fns.push(self.target(method.func.0 as usize, vec![held], span)?);
        }
        self.dyn_fns.insert((t, held), fns);
        Ok(())
    }

    /// Asks for the functions of the program that `op` on a value of type
    /// `ty` runs: its own, and those for its parts. The code that the
    /// backends generate for an operation finds them in `ops`. `span` is
    /// the first place in the program that needs it.
    fn queue_op(&mut self, op: Op, ty: Ty, span: Span) -> Result<(), Box<Diagnostic>> {
        if !self.user_ops.contains(&op) {
            return Ok(());
        }
        let mut todo = vec![ty];
        while let Some(ty) = todo.pop() {
            if self.ops.contains_key(&(op, ty)) {
                continue;
            }
            let (user, parts) = match self.tcx.op_impl(op, ty) {
                OpImpl::User(f, args) => {
                    // The parts of a value are dropped after its `drop`.
                    let parts = op == Op::Drop;
                    (Some(self.target(f.0 as usize, args, span)?), parts)
                }
                OpImpl::Builtin => (None, true),
            };
            self.ops.insert((op, ty), user);
            if parts {
                todo.extend(self.tcx.op_parts(op, ty));
            }
        }
        Ok(())
    }

    /// The index in the result of function `i` of the generic program, or
    /// of its instance with the type arguments `args`, for the call at
    /// `span`. For the method of a trait, it is the one that the type
    /// `args[0]` has.
    fn target(
        &mut self,
        mut i: usize,
        mut args: Vec<Ty>,
        span: Span,
    ) -> Result<usize, Box<Diagnostic>> {
        if let Source::Generic(f) = &self.sources[i]
            && let Some((t, n)) = f.trait_method
        {
            let (f, its_args) = self.tcx.trait_fn(t, n, args[0]);
            (i, args) = (f.0 as usize, its_args);
        }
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
                callee.types_mut().iter_mut().for_each(&mut g);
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
        Rvalue::Cast(a, ty) | Rvalue::Dyn(a, ty) => {
            operand_ty(a, g);
            g(ty);
        }
        Rvalue::Aggregate(ty, ops) | Rvalue::Variant(ty, _, ops) | Rvalue::Vec(ty, ops) => {
            g(ty);
            for a in ops {
                operand_ty(a, g);
            }
        }
        Rvalue::FnValue { args, ty, .. } => {
            args.iter_mut().for_each(&mut *g);
            g(ty);
        }
        Rvalue::Closure { args, env, ty, .. } => {
            args.iter_mut().for_each(&mut *g);
            operand_ty(env, g);
            g(ty);
        }
        Rvalue::Ref(..)
        | Rvalue::FnRef(..)
        | Rvalue::Discriminant(_)
        | Rvalue::Clone(_)
        | Rvalue::Str(_) => {}
    }
}

/// The type of `op` in a function with the locals `locals`.
fn operand_type(tcx: &TyCtx, locals: &[LocalDecl], op: &Operand) -> Ty {
    match op {
        Operand::Copy(p) | Operand::Move(p) => {
            let ty = locals[p.local.0 as usize].ty;
            let part = |ty, &proj: &Proj| project_ty(tcx, ty, proj).expect("a valid projection");
            p.proj.iter().fold(ty, part)
        }
        Operand::Const(_, ty) => *ty,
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
    use ferro_sema::{AdtDef, AdtKind, AdtTemplate, FieldDef, FnId, ImplDef, ParamDef};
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
                    main: Some(0),
                    tests: vec![],
                    tcx: TyCtx::new(),
                    ops: HashMap::new(),
                    dyn_fns: HashMap::new(),
                    dyn_sigs: HashMap::new(),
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
                package: PackageId::ROOT,
                span: Span::default(),
                generics: generics.to_vec(),
                trait_method: None,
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
        p.m.main = Some(3);
        crate::validate(&p.m).unwrap();
        let m = specialize(p.m.clone()).unwrap();
        crate::validate(&m).unwrap();
        assert_eq!(m.fns[m.main.unwrap()].name, "main");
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
    fn functions_used_as_values_are_instances_too() {
        // `main` uses `f[int]` as a value, and `f[T]` uses `id[Vec[T]]`.
        let mut p = Program::new();
        let (tp, t) = p.param("T", &[]);
        let (up, u) = p.param("U", &[]);
        let vec_t = p.vec(t);
        let unit_fn = p.m.tcx.intern(TyKind::Fn {
            mutable: false,
            sig: vec![Ty::UNIT],
        });
        let id_ty = p.m.tcx.intern(TyKind::Fn {
            mutable: false,
            sig: vec![vec_t, vec_t],
        });
        let value = |func, args: &[Ty], ty| Statement {
            kind: StatementKind::Assign(
                Place::local(Local(1)),
                Rvalue::FnValue {
                    func,
                    args: args.to_vec(),
                    ty,
                },
            ),
            span: Span::default(),
        };
        p.func("main", &[], &[unit_fn], &[]);
        p.func("f", &[tp], &[id_ty], &[]);
        p.func("id", &[up], &[u], &[]);
        p.m.fns[2].param_count = 1;
        p.m.fns[2].ret_ty = u;
        p.m.fns[2].locals[0].ty = u;
        p.m.fns[0].blocks[0].stmts = vec![value(1, &[Ty::I64], unit_fn)];
        p.m.fns[1].blocks[0].stmts = vec![value(2, &[vec_t], id_ty)];
        crate::validate(&p.m).unwrap();
        let m = specialize(p.m).unwrap();
        crate::validate(&m).unwrap();
        let names: Vec<String> = m.fns.iter().map(|f| f.full_name(&m.tcx)).collect();
        assert_eq!(names, ["main", "f[i64]", "id[Vec[i64]]"]);
        let used = |f: usize| match &m.fns[f].blocks[0].stmts[0].kind {
            StatementKind::Assign(_, rv) => rv.function().unwrap(),
            StatementKind::Consume(_) | StatementKind::Drop { .. } => unreachable!(),
        };
        assert_eq!(used(0), (1, &[][..]));
        assert_eq!(used(1), (2, &[][..]));
        let ty = m.fns[1].local_ty(Local(1));
        assert_eq!(m.tcx.display(ty), "fn(Vec[i64]) -> Vec[i64]");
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
            public: true,
        };
        let pair = p.m.tcx.add_template(AdtTemplate {
            name: "Pair".into(),
            span: Span::default(),
            home: None,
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
        p.m.main = Some(1);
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
    /// Declares `impl[params] bound for ty` with the function `f`.
    pub(crate) fn add_impl(
        p: &mut Program,
        bound: Bound,
        params: &[ParamId],
        ty: Ty,
        f: Option<u32>,
    ) {
        let def = ImplDef {
            bound,
            params: params.to_vec(),
            ty,
            span: Span::default(),
            methods: vec![f.map(FnId)],
        };
        p.m.tcx.add_impl(def).unwrap();
    }

    fn struct_kind(tys: &[Ty]) -> AdtKind {
        let field = |&ty: &Ty| FieldDef {
            name: "f".into(),
            sym: Symbol(0),
            ty,
            public: true,
        };
        AdtKind::Struct(tys.iter().map(field).collect())
    }

    #[test]
    fn operations_ask_for_the_functions_of_impls() {
        // `type File struct { name: String }`, with `Drop` and `Clone`, and
        // `type Pair[Q] struct { a: Q, b: File }`, with a `Drop` of its
        // own. `f[T]` clones and drops a `Vec[Pair[T]]`.
        let mut p = Program::new();
        let file = p.m.tcx.add_adt(AdtDef {
            name: "File".into(),
            span: Span::default(),
            home: None,
            kind: struct_kind(&[Ty::STRING]),
            builtin: None,
            generic: None,
        });
        let (qp, q) = p.param("Q", &[]);
        let pair = p.m.tcx.add_template(AdtTemplate {
            name: "Pair".into(),
            span: Span::default(),
            home: None,
            params: vec![qp],
            kind: struct_kind(&[q, file]),
            builtin: None,
        });
        let (up, u) = p.param("U", &[]);
        let (tp, t) = p.param("T", &[Bound::Clone]);
        let pair_u = p.m.tcx.instance(pair, vec![u]);
        let pair_t = p.m.tcx.instance(pair, vec![t]);
        let vec_pair = p.vec(pair_t);
        p.func("main", &[], &[], &[(1, &[Ty::I64])]);
        p.func("f", &[tp], &[vec_pair, vec_pair], &[]);
        p.func("File.drop", &[], &[], &[]);
        p.func("File.clone", &[], &[], &[]);
        p.func("Pair.drop", &[up], &[], &[]);
        add_impl(&mut p, Bound::Drop, &[], file, Some(2));
        add_impl(&mut p, Bound::Clone, &[], file, Some(3));
        add_impl(&mut p, Bound::Drop, &[up], pair_u, Some(4));
        // A type with a `Drop` is only cloned if it asks for it.
        let (cp, c) = p.param("C", &[Bound::Clone]);
        let pair_c = p.m.tcx.instance(pair, vec![c]);
        add_impl(&mut p, Bound::Clone, &[cp], pair_c, None);
        // The program's `==` is the compiler's version, which needs no
        // function.
        add_impl(&mut p, Bound::Eq, &[], file, None);
        let stmt = |kind| Statement {
            kind,
            span: Span::default(),
        };
        let (a, b) = (Place::local(Local(1)), Place::local(Local(2)));
        p.m.fns[1].blocks[0].stmts = vec![
            stmt(StatementKind::Assign(b, Rvalue::Clone(a.clone()))),
            stmt(StatementKind::Drop {
                place: a,
                flag: None,
            }),
        ];
        crate::validate(&p.m).unwrap();
        let mut m = specialize(p.m).unwrap();
        crate::validate(&m).unwrap();
        assert_eq!(
            summary(&m),
            [
                "f_main main: g0_f",
                "f_drop File.drop: ",
                "f_clone File.clone: ",
                "g0_f f[i64]: ",
                "g1_drop Pair.drop[i64]: ",
            ]
        );
        let pair_int = m.tcx.instance(pair, vec![Ty::I64]);
        let vec_pair = m.tcx.intern(TyKind::Vec(pair_int));
        let user = |op, ty| m.user_op(op, ty).map(|f| f.full_name(&m.tcx));
        assert_eq!(user(Op::Drop, file).as_deref(), Some("File.drop"));
        assert_eq!(user(Op::Clone, file).as_deref(), Some("File.clone"));
        assert_eq!(user(Op::Drop, pair_int).as_deref(), Some("Pair.drop[i64]"));
        assert_eq!(user(Op::Eq, file), None);
        // The compiler's versions are listed too, if they run.
        for (op, ty) in [
            (Op::Clone, pair_int),
            (Op::Clone, vec_pair),
            (Op::Drop, vec_pair),
        ] {
            assert_eq!(m.ops.get(&(op, ty)), Some(&None), "{op:?}");
        }
        assert!(!m.ops.contains_key(&(Op::Eq, file)));
    }

    #[test]
    fn a_clone_of_an_rc_copies_only_the_handle() {
        // `File` has a `Clone` and a `Drop`. `main` clones and drops an
        // `Rc[File]`: only the drop can reach the file.
        let mut p = Program::new();
        let file = p.m.tcx.add_adt(AdtDef {
            name: "File".into(),
            span: Span::default(),
            home: None,
            kind: struct_kind(&[Ty::STRING]),
            builtin: None,
            generic: None,
        });
        let rc = p.m.tcx.intern(TyKind::Rc(file));
        p.func("main", &[], &[rc, rc], &[]);
        p.func("File.drop", &[], &[], &[]);
        p.func("File.clone", &[], &[], &[]);
        add_impl(&mut p, Bound::Drop, &[], file, Some(1));
        add_impl(&mut p, Bound::Clone, &[], file, Some(2));
        let stmt = |kind| Statement {
            kind,
            span: Span::default(),
        };
        let (a, b) = (Place::local(Local(1)), Place::local(Local(2)));
        p.m.fns[0].blocks[0].stmts = vec![
            stmt(StatementKind::Assign(b, Rvalue::Clone(a.clone()))),
            stmt(StatementKind::Drop {
                place: a,
                flag: None,
            }),
        ];
        crate::validate(&p.m).unwrap();
        let m = specialize(p.m).unwrap();
        assert_eq!(m.ops.get(&(Op::Clone, rc)), Some(&None));
        assert_eq!(m.ops.get(&(Op::Clone, file)), None);
        assert_eq!(m.ops.get(&(Op::Drop, file)), Some(&Some(1)));
    }

    #[test]
    fn copies_of_impls_have_a_limit() {
        // Each `S[i]` has a `Drop` that drops an `S[i + 1]` of two other
        // types. The drop with too many copies is reported at the
        // statement that asks for it.
        let mut p = Program::new();
        let n = 20;
        let mut types = vec![];
        for i in 0..n {
            let (qp, q) = p.param("Q", &[]);
            types.push(p.m.tcx.add_template(AdtTemplate {
                name: format!("S{i}"),
                span: Span::default(),
                home: None,
                params: vec![qp],
                kind: struct_kind(&[q, Ty::STRING]),
                builtin: None,
            }));
        }
        let drops = |p: &mut Program, i: usize, tys: &[Ty]| {
            let f = &mut p.m.fns[i];
            for &ty in tys {
                f.locals.push(LocalDecl { ty, name: None });
                let place = Place::local(Local(f.locals.len() as u32 - 1));
                f.blocks[0].stmts.push(Statement {
                    kind: StatementKind::Drop { place, flag: None },
                    span: Span::new(i as u32, i as u32 + 1),
                });
            }
        };
        p.func("main", &[], &[], &[]);
        let first = p.m.tcx.instance(types[0], vec![Ty::I64]);
        drops(&mut p, 0, &[first]);
        for i in 0..n {
            let (tp, t) = p.param("T", &[]);
            let this = p.m.tcx.instance(types[i], vec![t]);
            p.func(&format!("S{i}.drop"), &[tp], &[], &[]);
            add_impl(&mut p, Bound::Drop, &[tp], this, Some(i as u32 + 1));
            if let Some(&next) = types.get(i + 1) {
                let parts = [p.vec(t), p.m.tcx.intern(TyKind::Rc(t))];
                let next = parts.map(|a| p.m.tcx.instance(next, vec![a]));
                drops(&mut p, i + 1, &next);
            }
        }
        crate::validate(&p.m).unwrap();
        let (msg, at) = refused(p);
        assert_eq!(
            msg,
            "the program needs more than 10000 copies of `S14.drop`"
        );
        assert_eq!(at, 14);
    }

    #[test]
    fn a_called_operation_becomes_a_call() {
        // `Clone.clone(&x)` for a `File` with an impl, and for an `int`.
        let mut p = Program::new();
        let file = p.m.tcx.add_adt(AdtDef {
            name: "File".into(),
            span: Span::default(),
            home: None,
            kind: struct_kind(&[]),
            builtin: None,
            generic: None,
        });
        let refs = [file, Ty::I64].map(|ty| p.m.tcx.intern(TyKind::Ref(false, ty)));
        p.func("main", &[], &[file, Ty::I64, refs[0], refs[1]], &[]);
        p.func("File.clone", &[], &[], &[]);
        add_impl(&mut p, Bound::Clone, &[], file, Some(1));
        let clone = &mut p.m.fns[1];
        clone.param_count = 1;
        clone.ret_ty = file;
        clone.locals = [file, refs[0]]
            .map(|ty| LocalDecl { ty, name: None })
            .into();
        let call = |ty, dest, arg, next| BasicBlock {
            stmts: vec![],
            term: Terminator::Call {
                callee: Callee::Op(Op::Clone, ty),
                args: vec![Operand::Copy(Place::local(Local(arg)))],
                dest: Place::local(Local(dest)),
                target: Some(BlockId(next)),
                span: Span::default(),
            },
        };
        let end = p.m.fns[0].blocks.pop().unwrap();
        p.m.fns[0].blocks = vec![call(file, 1, 3, 1), call(Ty::I64, 2, 4, 2), end];
        crate::validate(&p.m).unwrap();
        let m = specialize(p.m).unwrap();
        crate::validate(&m).unwrap();
        let callee = |b: usize| match &m.fns[0].blocks[b].term {
            Terminator::Call { callee, .. } => callee,
            _ => panic!("no call"),
        };
        assert!(matches!(callee(0), Callee::Fn(1, args) if args.is_empty()));
        assert!(matches!(callee(1), Callee::Op(Op::Clone, Ty::I64)));
    }
}
