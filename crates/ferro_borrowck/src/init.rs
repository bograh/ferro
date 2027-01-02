//! Initialization dataflow over the locals of a FIR function.
//!
//! Every statement and terminator is described by its `Effect`s on whole
//! locals, in execution order. `InitAnalysis` runs them forward to a fixed
//! point and records the state at the entry of every block; a client
//! walks a block from that state with `InitState::apply` to get the state
//! at any statement.

use ferro_diag::Span;
use ferro_fir::*;

/// What one statement or terminator does to a local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The local, or a part of it, is read or borrowed, or a part of it is
    /// assigned. It must not have been moved.
    Use(Local),
    /// The whole local is moved (`Operand::Move` or `Consume`). It must
    /// not have been moved already.
    Move(Local),
    /// The whole local is assigned.
    Init(Local),
    /// The whole local is dropped: it holds no value afterwards. Dropping
    /// a value that was moved away is not a use (elaboration removes such
    /// drops).
    Drop(Local),
}

/// The effects of `s`, in order.
pub fn statement_effects(s: &Statement) -> Vec<Effect> {
    let mut out = vec![];
    match &s.kind {
        StatementKind::Assign(place, rv) => {
            rvalue_effects(rv, &mut out);
            write_effects(place, &mut out);
        }
        StatementKind::Consume(place) => out.push(Effect::Move(place.local)),
        StatementKind::Drop { place, .. } if place.proj.is_empty() => {
            out.push(Effect::Drop(place.local))
        }
        StatementKind::Drop { place, .. } => use_effects(place, &mut out),
    }
    out
}

/// The effects of `t`, in order. A call's destination is assigned when
/// the call returns, after its arguments are read.
pub fn terminator_effects(t: &Terminator) -> Vec<Effect> {
    let mut out = vec![];
    match t {
        Terminator::Branch { cond, .. } => operand_effect(cond, &mut out),
        Terminator::Call {
            callee, args, dest, ..
        } => {
            for a in args {
                operand_effect(a, &mut out);
            }
            // A callee that reads a place must say so here.
            match callee {
                Callee::Value(p) => use_effects(p, &mut out),
                Callee::Fn(..)
                | Callee::Dyn(..)
                | Callee::Op(..)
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
                | Callee::Go(_)
                | Callee::TaskJoin
                | Callee::Time(_)
                | Callee::Process(_) => {}
            }
            write_effects(dest, &mut out);
        }
        Terminator::Goto(_) | Terminator::Return | Terminator::Unreachable => {}
    }
    out
}

/// A write to `place`: initializes a whole local, or uses the local whose
/// part it assigns.
fn write_effects(place: &Place, out: &mut Vec<Effect>) {
    if place.proj.is_empty() {
        out.push(Effect::Init(place.local));
    } else {
        use_effects(place, out);
    }
}

/// A read, borrow or partial write of `place`: uses its local, and the
/// locals holding its indices.
fn use_effects(place: &Place, out: &mut Vec<Effect>) {
    out.extend(place.index_locals().map(Effect::Use));
    out.push(Effect::Use(place.local));
}

fn operand_effect(op: &Operand, out: &mut Vec<Effect>) {
    match op {
        Operand::Copy(p) => use_effects(p, out),
        Operand::Move(p) => out.push(Effect::Move(p.local)),
        Operand::Const(..) => {}
    }
}

fn rvalue_effects(rv: &Rvalue, out: &mut Vec<Effect>) {
    match rv {
        Rvalue::Use(a)
        | Rvalue::Unary(_, a)
        | Rvalue::Cast(a, _)
        | Rvalue::BoxNew(a)
        | Rvalue::BoxInner(a)
        | Rvalue::Dyn(a, _)
        | Rvalue::Closure { env: a, .. } => operand_effect(a, out),
        Rvalue::Binary(_, a, b) => {
            operand_effect(a, out);
            operand_effect(b, out);
        }
        Rvalue::Aggregate(_, ops) | Rvalue::Variant(_, _, ops) | Rvalue::Vec(_, ops) => {
            for op in ops {
                operand_effect(op, out);
            }
        }
        Rvalue::Ref(_, p) | Rvalue::FnRef(_, p) | Rvalue::Discriminant(p) | Rvalue::Clone(p) => {
            use_effects(p, out)
        }
        Rvalue::Str(_) | Rvalue::FnValue { .. } => {}
    }
}

/// What is known about one local at a program point, over all paths that
/// reach it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalInit {
    /// On some path, the local holds a value.
    pub maybe_init: bool,
    /// On some path, the local holds no value: it was never assigned, or
    /// it was moved.
    pub maybe_uninit: bool,
    /// The moves of the local that reach this point without an assignment
    /// in between, on some path: the one that comes first in the source.
    pub moved_at: Option<Span>,
}

impl LocalInit {
    /// Merges what is known on another path into this. Every field is the
    /// union, or the minimum, over the paths, so the order in which paths
    /// are merged doesn't matter: E0301 always names the same move.
    fn join(&mut self, other: LocalInit) -> bool {
        let old = *self;
        self.maybe_init |= other.maybe_init;
        self.maybe_uninit |= other.maybe_uninit;
        self.moved_at = [self.moved_at, other.moved_at]
            .into_iter()
            .flatten()
            .min_by_key(|s| (s.lo, s.hi));
        *self != old
    }
}

/// The `LocalInit` of every local of a function, indexed by `Local`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitState {
    locals: Vec<LocalInit>,
}

impl InitState {
    /// The state at function entry: the parameters hold values and every
    /// other local (the return slot included) is uninitialized.
    pub fn entry(f: &FirFn) -> InitState {
        let locals = (0..f.locals.len())
            .map(|i| {
                let param = (1..=f.param_count).contains(&i);
                LocalInit {
                    maybe_init: param,
                    maybe_uninit: !param,
                    moved_at: None,
                }
            })
            .collect();
        InitState { locals }
    }

    pub fn local(&self, l: Local) -> LocalInit {
        self.locals[l.0 as usize]
    }

    /// Applies `effect`, which happens at `span`.
    pub fn apply(&mut self, effect: Effect, span: Span) {
        match effect {
            Effect::Use(_) => {}
            Effect::Move(l) => {
                self.locals[l.0 as usize] = LocalInit {
                    maybe_init: false,
                    maybe_uninit: true,
                    moved_at: Some(span),
                }
            }
            Effect::Init(l) => {
                self.locals[l.0 as usize] = LocalInit {
                    maybe_init: true,
                    maybe_uninit: false,
                    moved_at: None,
                }
            }
            Effect::Drop(l) => {
                let local = &mut self.locals[l.0 as usize];
                local.maybe_init = false;
                local.maybe_uninit = true;
            }
        }
    }

    /// Merges the state of another path into this one. Returns true if
    /// anything changed.
    fn join(&mut self, other: &InitState) -> bool {
        let mut changed = false;
        for (a, b) in self.locals.iter_mut().zip(&other.locals) {
            changed |= a.join(*b);
        }
        changed
    }
}

/// The span to blame for the effects of a terminator: the call for a call.
/// Lowering reads every operand inside a local that can be moved into a
/// temporary first, with the operand's own span, so a call only blames
/// itself for arguments it computed. Other terminators only read Copy
/// locals, so they never report errors or record moves.
pub fn terminator_span(t: &Terminator) -> Span {
    match t {
        Terminator::Call { span, .. } => *span,
        _ => Span::default(),
    }
}

/// The state at the entry of every block of a function.
#[derive(Debug)]
pub struct InitAnalysis {
    /// `None` for blocks that can't be reached.
    entry: Vec<Option<InitState>>,
}

impl InitAnalysis {
    pub fn compute(f: &FirFn) -> InitAnalysis {
        InitAnalysis::compute_counting(f).0
    }

    /// `compute`, and the number of times it visited a block.
    ///
    /// Each pass visits the blocks whose entry state changed since their
    /// last visit, in reverse postorder. All predecessors of a block come
    /// before it, except those that jump back to the start of a loop, so
    /// without loops one visit per block is enough. Only a jump back asks
    /// for another pass, and a move can't need more jumps back to reach a
    /// block than loops are nested: a block in a function whose loops nest
    /// `d` deep is visited at most `d + 1` times.
    ///
    /// The order decides only how much work this is, not the result:
    /// `LocalInit::join` gives the same state in any order.
    fn compute_counting(f: &FirFn) -> (InitAnalysis, usize) {
        let order = reverse_postorder(f);
        let mut position = vec![usize::MAX; f.blocks.len()];
        for (i, bb) in order.iter().enumerate() {
            position[bb.0 as usize] = i;
        }
        let mut entry: Vec<Option<InitState>> = vec![None; f.blocks.len()];
        entry[0] = Some(InitState::entry(f));
        // The blocks to visit, by position in `order`, and the first of
        // them that this pass has already gone past.
        let mut queued = vec![false; order.len()];
        queued[0] = true;
        let mut next_pass = Some(0);
        let mut visits = 0;
        // Reused, so that a visit doesn't allocate a state.
        let mut state = InitState { locals: vec![] };
        while let Some(start) = next_pass.take() {
            for i in start..order.len() {
                if !std::mem::take(&mut queued[i]) {
                    continue;
                }
                visits += 1;
                let bb = order[i].0 as usize;
                let block = &f.blocks[bb];
                let at_entry = entry[bb].as_ref().expect("queued blocks are reached");
                state.locals.clone_from(&at_entry.locals);
                for s in &block.stmts {
                    for e in statement_effects(s) {
                        state.apply(e, s.span);
                    }
                }
                let span = terminator_span(&block.term);
                for e in terminator_effects(&block.term) {
                    state.apply(e, span);
                }
                for succ in block.term.successors() {
                    let changed = match &mut entry[succ.0 as usize] {
                        Some(old) => old.join(&state),
                        slot @ None => {
                            *slot = Some(state.clone());
                            true
                        }
                    };
                    if changed {
                        let p = position[succ.0 as usize];
                        queued[p] = true;
                        if p <= i {
                            next_pass = Some(next_pass.map_or(p, |first: usize| first.min(p)));
                        }
                    }
                }
            }
        }
        (InitAnalysis { entry }, visits)
    }

    /// The state at the entry of `bb`, or `None` if no path reaches it.
    pub fn entry(&self, bb: BlockId) -> Option<&InitState> {
        self.entry[bb.0 as usize].as_ref()
    }
}

/// The blocks that can be reached, each before its successors except where
/// a loop jumps back. Keeps its own stack: a large function has more
/// blocks than fit in recursive calls.
fn reverse_postorder(f: &FirFn) -> Vec<BlockId> {
    let successors = |bb: BlockId| f.blocks[bb.0 as usize].term.successors().into_iter();
    let mut seen = vec![false; f.blocks.len()];
    seen[0] = true;
    let mut order = vec![];
    // The path to the current block, with the successors still to follow.
    let mut stack = vec![(BlockId(0), successors(BlockId(0)))];
    while let Some((bb, rest)) = stack.last_mut() {
        match rest.next() {
            Some(succ) => {
                if !std::mem::replace(&mut seen[succ.0 as usize], true) {
                    stack.push((succ, successors(succ)));
                }
            }
            None => {
                order.push(*bb);
                stack.pop();
            }
        }
    }
    order.reverse();
    order
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use super::*;

    /// Runs the analysis on the only function of `src`. Returns the number
    /// of blocks that can be reached, and of visits.
    fn count(src: &str) -> (usize, usize) {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        let fir = ferro_fir::lower_module(&m, &t, &interner);
        let (analysis, visits) = InitAnalysis::compute_counting(&fir.fns[0]);
        (analysis.entry.iter().flatten().count(), visits)
    }

    #[test]
    fn blocks_outside_loops_are_visited_once() {
        let mut src = String::from("fn main() {\nvar t = 0\n");
        for i in 0..300 {
            src += &format!("let s{i} = \"x\"\nif t > {i} {{ t += s{i}.len() }}\n");
        }
        src += "println(\"{}\", t)\n}";
        let (blocks, visits) = count(&src);
        assert!(blocks > 600, "{blocks} blocks");
        assert_eq!(visits, blocks);
    }

    #[test]
    fn loops_are_visited_once_more_per_level() {
        // 20 nests of 5 loops. Each level moves its own box in its last
        // statement, and assigns it again at the start of the next
        // iteration.
        let depth = 5;
        let mut src = String::from("fn main() {\nvar t = 0\n");
        for i in 0..20 {
            for d in 0..depth {
                src += &format!("var b{i}_{d} = Box.new(t)\n");
            }
            for d in 0..depth {
                src += &format!("while t < {d} {{\nb{i}_{d} = Box.new(t)\n");
            }
            for d in (0..depth).rev() {
                src += &format!("let c{i}_{d} = b{i}_{d}\nif *c{i}_{d} > 5 {{ continue }}\n}}\n");
            }
        }
        src += "}";
        let (blocks, visits) = count(&src);
        assert!(blocks > 500, "{blocks} blocks");
        assert!(visits > blocks, "{visits} visits of {blocks} blocks");
        assert!(
            visits <= blocks * (depth + 1),
            "{visits} visits of {blocks} blocks"
        );
    }

    #[test]
    fn long_functions_do_not_overflow_the_stack() {
        let n = 100_000;
        let mut blocks: Vec<BasicBlock> = (1..n)
            .map(|i| BasicBlock {
                stmts: vec![],
                term: Terminator::Goto(BlockId(i)),
            })
            .collect();
        blocks.push(BasicBlock {
            stmts: vec![],
            term: Terminator::Return,
        });
        let f = FirFn {
            name: "f".into(),
            symbol: "f_f".into(),
            package: PackageId::ROOT,
            span: ferro_diag::Span::default(),
            generics: vec![],
            trait_method: None,
            type_args: vec![],
            param_count: 0,
            ret_ty: Ty::UNIT,
            locals: vec![LocalDecl {
                ty: Ty::UNIT,
                name: None,
            }],
            blocks,
        };
        assert_eq!(InitAnalysis::compute_counting(&f).1, n as usize);
    }
}
