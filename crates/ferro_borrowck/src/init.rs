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
        Terminator::Call { args, dest, .. } => {
            for a in args {
                operand_effect(a, &mut out);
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
        | Rvalue::BoxInner(a) => operand_effect(a, out),
        Rvalue::Binary(_, a, b) => {
            operand_effect(a, out);
            operand_effect(b, out);
        }
        Rvalue::Aggregate(_, ops) | Rvalue::Variant(_, _, ops) | Rvalue::Vec(_, ops) => {
            for op in ops {
                operand_effect(op, out);
            }
        }
        Rvalue::Ref(_, p) | Rvalue::Discriminant(p) | Rvalue::Clone(p) => use_effects(p, out),
        Rvalue::Str(_) => {}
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
        let mut entry: Vec<Option<InitState>> = vec![None; f.blocks.len()];
        entry[0] = Some(InitState::entry(f));
        let mut work = vec![BlockId(0)];
        while let Some(bb) = work.pop() {
            let block = &f.blocks[bb.0 as usize];
            let mut state = entry[bb.0 as usize]
                .clone()
                .expect("queued blocks are reached");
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
                if changed && !work.contains(&succ) {
                    work.push(succ);
                }
            }
        }
        InitAnalysis { entry }
    }

    /// The state at the entry of `bb`, or `None` if no path reaches it.
    pub fn entry(&self, bb: BlockId) -> Option<&InitState> {
        self.entry[bb.0 as usize].as_ref()
    }
}
