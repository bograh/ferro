//! Drop elaboration: decides which of the drops that lowering emitted
//! actually run.
//!
//! Lowering drops every local that needs it at every exit from its scope,
//! whether or not it still holds a value there. Using the initialization
//! dataflow, each drop of a whole local `L` is
//!
//! - removed if `L` holds no value on any path that reaches it (it was
//!   moved, or never assigned);
//! - kept as it is if `L` holds a value on every path;
//! - otherwise guarded by a *drop flag*: a new `bool` local that is true
//!   exactly while `L` holds a value.
//!
//! A flag is set to true after each assignment of all of `L`, and to false
//! at entry (unless `L` is a parameter) and after each move, consume or
//! drop of `L`. A call that assigns `L` sets the flag at the start of the
//! block it returns to, which has the call as its only predecessor. A
//! call that moves `L` into an argument clears the flag before the call.
//!
//! Drops of parts of a local (`p.b` before `p.b = v`, the residue of a
//! pattern) are kept as they are: E0301 guarantees the local holds a
//! value there.

use std::collections::HashMap;

use ferro_fir::*;

use crate::init::{Effect, InitAnalysis, InitState, statement_effects, terminator_effects};

/// Elaborates the drops of every function. Runs after `check`, on a
/// program without errors.
pub fn elaborate_drops(m: &mut FirModule) {
    for f in &mut m.fns {
        elaborate_fn(f);
    }
}

/// What happens to one `Drop` of a whole local.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Remove,
    Keep,
    Flag,
}

fn elaborate_fn(f: &mut FirFn) {
    let decisions = decide(f);
    let mut flags: HashMap<Local, Local> = HashMap::new();
    let mut order: Vec<_> = decisions.iter().collect();
    order.sort_by_key(|(k, _)| **k);
    for (&(bb, i), &d) in order {
        if d == Decision::Flag
            && let StatementKind::Drop { place, .. } = &f.blocks[bb].stmts[i].kind
            && !flags.contains_key(&place.local)
        {
            f.locals.push(LocalDecl {
                ty: Ty::BOOL,
                name: None,
            });
            flags.insert(place.local, Local(f.locals.len() as u32 - 1));
        }
    }
    // Where a call returns, the flag of its destination is set.
    let mut call_inits: HashMap<usize, Local> = HashMap::new();
    for bb in &f.blocks {
        if let Terminator::Call {
            dest,
            target: Some(t),
            ..
        } = &bb.term
            && dest.proj.is_empty()
            && flags.contains_key(&dest.local)
        {
            call_inits.insert(t.0 as usize, dest.local);
        }
    }
    let param_count = f.param_count;
    for (bb, block) in f.blocks.iter_mut().enumerate() {
        let old = std::mem::take(&mut block.stmts);
        let mut stmts = vec![];
        if bb == 0 {
            let mut entry: Vec<(Local, Local)> = flags.iter().map(|(&l, &f)| (l, f)).collect();
            entry.sort_by_key(|(l, _)| l.0);
            let span = old.first().map(|s| s.span).unwrap_or_default();
            for (l, flag) in entry {
                let is_param = (1..=param_count).contains(&(l.0 as usize));
                stmts.push(set_flag(flag, is_param, span));
            }
        }
        if let Some(l) = call_inits.get(&bb) {
            let span = old.first().map(|s| s.span).unwrap_or_default();
            stmts.push(set_flag(flags[l], true, span));
        }
        for (i, mut s) in old.into_iter().enumerate() {
            if let Some(d) = decisions.get(&(bb, i)) {
                let StatementKind::Drop { place, flag } = &mut s.kind else {
                    unreachable!("decisions are about drops");
                };
                match d {
                    Decision::Remove => continue,
                    Decision::Keep => {}
                    Decision::Flag => *flag = Some(flags[&place.local]),
                }
            }
            let updates = flag_updates(&statement_effects(&s), &flags);
            let span = s.span;
            stmts.push(s);
            for (flag, value) in updates {
                stmts.push(set_flag(flag, value, span));
            }
        }
        // Moves into call arguments clear their flags before the call.
        let span = crate::init::terminator_span(&block.term);
        for (flag, value) in flag_updates(&terminator_effects(&block.term), &flags) {
            if !value {
                stmts.push(set_flag(flag, false, span));
            }
        }
        block.stmts = stmts;
    }
}

/// The decision for every `Drop` of a whole local, by (block, statement
/// index). Drops in blocks that can't be reached are removed.
fn decide(f: &FirFn) -> HashMap<(usize, usize), Decision> {
    let analysis = InitAnalysis::compute(f);
    let mut decisions = HashMap::new();
    for (bb, block) in f.blocks.iter().enumerate() {
        let mut state: Option<InitState> = analysis.entry(BlockId(bb as u32)).cloned();
        for (i, s) in block.stmts.iter().enumerate() {
            if let StatementKind::Drop { place, .. } = &s.kind
                && place.proj.is_empty()
            {
                let d = match &state {
                    None => Decision::Remove,
                    Some(state) => {
                        let init = state.local(place.local);
                        if !init.maybe_init {
                            Decision::Remove
                        } else if init.maybe_uninit {
                            Decision::Flag
                        } else {
                            Decision::Keep
                        }
                    }
                };
                decisions.insert((bb, i), d);
            }
            if let Some(state) = &mut state {
                for e in statement_effects(s) {
                    state.apply(e, s.span);
                }
            }
        }
    }
    decisions
}

/// The values the flags of `flags` must have after `effects`: the last
/// effect on each flagged local decides.
fn flag_updates(effects: &[Effect], flags: &HashMap<Local, Local>) -> Vec<(Local, bool)> {
    let mut out: Vec<(Local, bool)> = vec![];
    for e in effects {
        let (l, value) = match *e {
            Effect::Init(l) => (l, true),
            Effect::Move(l) | Effect::Drop(l) => (l, false),
            Effect::Use(_) => continue,
        };
        let Some(&flag) = flags.get(&l) else {
            continue;
        };
        out.retain(|(f, _)| *f != flag);
        out.push((flag, value));
    }
    out
}

fn set_flag(flag: Local, value: bool, span: ferro_diag::Span) -> Statement {
    Statement {
        kind: StatementKind::Assign(Place::local(flag), Rvalue::Use(Operand::bool(value))),
        span,
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use super::*;

    /// The elaborated FIR of function `index` of `src`.
    fn elaborated(src: &str, index: usize) -> String {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        let mut fir = ferro_fir::lower_module(&m, &t, &interner);
        crate::check(&fir, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        elaborate_drops(&mut fir);
        ferro_fir::validate(&fir).unwrap();
        pretty_fn(&fir, &fir.fns[index])
    }

    #[test]
    fn drops_at_scope_end_are_unconditional() {
        // Locals are dropped in reverse order; the temporary moved into
        // the tuple needs no drop.
        let src = "fn f() {\n    let a = Box.new(1)\n    let b = (Box.new(2), 3)\n}\nfn main() {}";
        let expected = "\
fn f() -> () {
    let _1: Box[i64] // a
    let _2: (Box[i64], i64) // b
    let _3: Box[i64]
  bb0:
    _1 = box_new(1)
    _3 = box_new(2)
    _2 = (Box[i64], i64) { move _3, 3 }
    _0 = ()
    drop _2
    drop _1
    return
}
";
        assert_eq!(elaborated(src, 0), expected);
    }

    #[test]
    fn moved_values_are_not_dropped() {
        // `b` is moved into `take` and the parameter `a` into the return
        // value: neither is dropped.
        let src = "fn take(b: Box[int]) {}
fn f(a: Box[int]) -> Box[int] {
    let b = Box.new(1)
    take(b)
    a
}
fn main() {}";
        let expected = "\
fn f(_1: Box[i64]) -> Box[i64] {
    let _2: Box[i64] // b
    let _3: ()
    let _4: Box[i64]
  bb0:
    _2 = box_new(1)
    _4 = move _2
    _3 = take(move _4) -> bb1
  bb1:
    _0 = move _1
    return
}
";
        assert_eq!(elaborated(src, 1), expected);
    }

    #[test]
    fn conditional_moves_need_flags() {
        // `a` is moved on one path only: its drop at the end of the block
        // runs if the flag `_3` says it still holds a value. The flag is
        // cleared before the call that moves `a`.
        let src = "fn take(b: Box[int]) {}
fn f(c: bool) {
    let a = Box.new(1)
    if c { take(a) }
}
fn main() {}";
        let expected = "\
fn f(_1: bool) -> () {
    let _2: Box[i64] // a
    let _3: Box[i64]
    let _4: bool
  bb0:
    _4 = false
    _2 = box_new(1)
    _4 = true
    branch _1 -> bb1, bb2
  bb1:
    _3 = move _2
    _4 = false
    _0 = take(move _3) -> bb4
  bb2:
    _0 = ()
    goto bb3
  bb3:
    drop _2 if _4
    _4 = false
    return
  bb4:
    goto bb3
}
";
        assert_eq!(elaborated(src, 1), expected);
    }

    #[test]
    fn question_mark_drops_live_locals() {
        // On `None`, `?` returns at once: `a` is dropped there, `b` was
        // never made, and the operand was consumed.
        let src = "fn f(o: Option[int]) -> Option[int] {
    let a = Box.new(1)
    let x = o?
    let b = Box.new(2)
    Some(x + *a + *b)
}
fn main() {}";
        let expected = "\
fn f(_1: Option[i64]) -> Option[i64] {
    let _2: Box[i64] // a
    let _3: i64 // x
    let _4: Option[i64]
    let _5: u32
    let _6: bool
    let _7: Box[i64] // b
    let _8: i64
    let _9: i64
    let _10: i64
    let _11: i64
    let _12: i64
  bb0:
    _2 = box_new(1)
    _4 = move _1
    _5 = discriminant(_4)
    _6 = _5 == 1
    branch _6 -> bb1, bb2
  bb1:
    _3 = _4.v1.0
    consume _4
    _7 = box_new(2)
    _10 = _3
    _11 = (*_2)
    _9 = _10 + _11
    _12 = (*_7)
    _8 = _9 + _12
    _0 = Option[i64].Some(_8)
    drop _7
    drop _2
    return
  bb2:
    _0 = Option[i64].None
    consume _4
    drop _2
    return
}
";
        assert_eq!(elaborated(src, 0), expected);
    }

    #[test]
    fn strings_are_dropped_unless_moved() {
        // `+` reads `a` without moving it, so both `a` and the literal's
        // temporary are dropped; `b` is moved into the tuple (through a
        // temporary, which fixes its value before the next element).
        let src = "fn f() -> (String, int) {
    let a = \"x\"
    let b = a + \"y\"
    (b, 1)
}
fn main() {}";
        let expected = "\
fn f() -> (String, i64) {
    let _1: String // a
    let _2: String // b
    let _3: &String
    let _4: String
    let _5: String
  bb0:
    _1 = \"x\"
    _3 = &_1
    _4 = \"y\"
    _2 = (*_3) + _4
    drop _4
    _5 = move _2
    _0 = (String, i64) { move _5, 1 }
    drop _1
    return
}
";
        assert_eq!(elaborated(src, 0), expected);
    }

    #[test]
    fn for_loops_drop_their_temporaries() {
        // The cloned vector lives until the loop ends: `break` (bb9) goes
        // to the exit, which drops it, and `return` (bb5) drops it too.
        // `b` is dropped at the end of every iteration and on both exits.
        let src = "fn f(v: &Vec[int]) -> int {
    for x in &v.clone() {
        let b = Box.new(*x)
        if *b == 2 { return 1 }
        if *b == 3 { break }
    }
    0
}
fn main() {}";
        let expected = "\
fn f(_1: &Vec[i64]) -> i64 {
    let _2: ()
    let _3: Vec[i64]
    let _4: &Vec[i64]
    let _5: i64
    let _6: i64
    let _7: bool
    let _8: &i64
    let _9: &i64 // x
    let _10: ()
    let _11: Box[i64] // b
    let _12: ()
    let _13: bool
    let _14: i64
    let _15: bool
    let _16: i64
  bb0:
    _3 = clone((*_1))
    _4 = &_3
    _5 = Vec.len(_4) -> bb1
  bb1:
    _6 = 0
    goto bb2
  bb2:
    _7 = _6 < _5
    branch _7 -> bb3, bb4
  bb3:
    _8 = &_3[_6]
    _9 = _8
    _6 = _6 + 1
    _11 = box_new((*_9))
    _14 = (*_11)
    _13 = _14 == 2
    branch _13 -> bb5, bb6
  bb4:
    drop _3
    _2 = ()
    _0 = 0
    return
  bb5:
    _0 = 1
    drop _11
    drop _3
    return
  bb6:
    _12 = ()
    goto bb7
  bb7:
    _16 = (*_11)
    _15 = _16 == 3
    branch _15 -> bb9, bb10
  bb8:
    goto bb7
  bb9:
    drop _11
    goto bb4
  bb10:
    _10 = ()
    goto bb11
  bb11:
    drop _11
    goto bb2
  bb12:
    goto bb11
}
";
        assert_eq!(elaborated(src, 0), expected);
    }

    #[test]
    fn reassignment_drops_the_old_value() {
        // In the loop, `a` may have been moved by `take`: the assignment
        // drops the old value only if the flag is set, then sets it. A call
        // that assigns `a` sets the flag where it returns.
        let src = "fn take(b: Box[int]) {}
fn make() -> Box[int] { Box.new(0) }
fn f(c: bool) {
    var a = make()
    while c {
        if c { take(a) }
        a = Box.new(2)
    }
}
fn main() {}";
        let got = elaborated(src, 2);
        assert!(
            got.contains("_2 = make() -> bb1\n  bb1:\n    _7 = true\n"),
            "{got}"
        );
        assert!(
            got.contains("drop _2 if _7\n    _7 = false\n    _2 = move _6\n    _7 = true\n"),
            "{got}"
        );
        // After the loop, `a` always holds a value.
        assert!(got.contains("    drop _2\n"), "{got}");
    }
}
