//! E0301: use of a moved value.

use ferro_diag::{Diagnostic, Diagnostics, Span};
use ferro_fir::*;

use crate::init::{
    Effect, InitAnalysis, InitState, statement_effects, terminator_effects, terminator_span,
};

/// Reports every use of a local after a move that may reach it, once per
/// local.
pub fn check(m: &FirModule, diags: &mut Diagnostics) {
    for f in &m.fns {
        m.tcx.write_for(f.package);
        check_fn(m, f, diags);
    }
}

fn check_fn(m: &FirModule, f: &FirFn, diags: &mut Diagnostics) {
    let analysis = InitAnalysis::compute(f);
    let mut reported = vec![false; f.locals.len()];
    for (i, block) in f.blocks.iter().enumerate() {
        let Some(state) = analysis.entry(BlockId(i as u32)) else {
            continue;
        };
        let mut state = state.clone();
        let mut run = |effects: Vec<Effect>, span: Span, state: &mut InitState| {
            for e in effects {
                if let Effect::Use(l) | Effect::Move(l) = e
                    && let Some(moved_at) = state.local(l).moved_at
                    && !reported[l.0 as usize]
                {
                    reported[l.0 as usize] = true;
                    diags.push(moved_error(m, f, l, span, moved_at));
                }
                state.apply(e, span);
            }
        };
        for s in &block.stmts {
            run(statement_effects(s), s.span, &mut state);
        }
        let span = terminator_span(&block.term);
        run(terminator_effects(&block.term), span, &mut state);
    }
}

fn moved_error(m: &FirModule, f: &FirFn, l: Local, used: Span, moved: Span) -> Diagnostic {
    let decl = &f.locals[l.0 as usize];
    let name = decl.name.as_deref().unwrap_or("value");
    let ty = m.tcx.display(decl.ty);
    let copy = format!("move a copy: `{name}.clone()`");
    let copy = match m.tcx.find_impl(Bound::Clone, decl.ty) {
        Ok(_) => format!(", or {copy}"),
        // It can't be copied.
        Err(missing)
            if m.tcx.has_drop_impl(missing.ty) || m.tcx.never_cloned(decl.ty).is_some() =>
        {
            String::new()
        }
        // A type parameter, or a type with one inside.
        Err(_) => format!(", or add the bound `Clone` to its type parameter and {copy}"),
    };
    // Nothing else moves a value that is Copy.
    let env = taken_into(m, f, l, moved);
    let closure = m.tcx.is_copy(decl.ty) || env.is_some();
    // A move by the use itself, or after it in the source, reached it
    // around a loop. (A move inside the use, as in `(p, p)`, didn't.)
    let into = if closure { " into the closure" } else { "" };
    let moved_label = if moved == used || moved.lo >= used.hi {
        format!("value moved{into} here, in an earlier iteration of the loop")
    } else {
        format!("value moved{into} here")
    };
    let d = Diagnostic::error("E0301", format!("use of moved value `{name}`"))
        .primary(used, "value used here after move")
        .secondary(moved, moved_label);
    if m.tcx.is_copy(decl.ty) {
        return d
            .note(format!(
                "the closure changes `{name}`, so it takes it: otherwise it would change a copy of its own"
            ))
            .hint(format!(
                "to use both, give the closure a variable of its own, made before it: `var x = {name}`"
            ));
    }
    let d = d.note(format!(
        "`{name}` has type `{ty}`, which is moved, not copied"
    ));
    if m.tcx.task_result(decl.ty).is_some() {
        return d.note("a task is joined once: `join` takes it");
    }
    if into_goroutine(f, moved) {
        let d = d.note("a goroutine owns everything it is given");
        if !m.tcx.satisfies(decl.ty, Bound::Clone) {
            return d;
        }
        return d.hint(format!(
            "to use both, give the goroutine a copy, made before it: `let x = {name}.clone()`, or share the value through an `Rc`"
        ));
    }
    if closure {
        let d = match env.is_none_or(|env| is_stored(f, env)) {
            true => d.note("a closure takes what it uses, unless it is passed straight to a function that takes a `&fn(..)` or `&mut fn(..)`"),
            false => d.note(format!(
                "the closure gives `{name}` away, so it takes it, whether or not it is called"
            )),
        };
        if !m.tcx.satisfies(decl.ty, Bound::Clone) {
            return d;
        }
        return d.hint(format!(
            "to use both, give the closure a copy, made before it: `let x = {name}.clone()`"
        ));
    }
    d.hint(format!(
        "borrow it with `&{name}` instead of moving it{copy}"
    ))
}

/// Whether the move at `moved` is into a goroutine: it is part of a `go`.
fn into_goroutine(f: &FirFn, moved: Span) -> bool {
    f.blocks.iter().any(|bb| match &bb.term {
        Terminator::Call {
            callee: Callee::Go(_),
            span,
            ..
        } => span.lo <= moved.lo && moved.hi <= span.hi,
        _ => false,
    })
}

/// The environment that the move of `l` at `moved` is for, if it is into a
/// new closure: a temporary takes it there, which is then a part of the
/// environment.
fn taken_into(m: &FirModule, f: &FirFn, l: Local, moved: Span) -> Option<Local> {
    f.blocks.iter().find_map(|bb| {
        let mut taken = bb.stmts.iter().filter_map(|s| match &s.kind {
            StatementKind::Assign(to, Rvalue::Use(Operand::Move(from))) => {
                (from.local == l && s.span == moved).then_some(to.local)
            }
            _ => None,
        });
        taken.find_map(|tmp| {
            bb.stmts.iter().find_map(|s| match &s.kind {
                StatementKind::Assign(env, Rvalue::Aggregate(ty, ops)) => {
                    let into = matches!(m.tcx.kind(*ty), TyKind::Env(_))
                        && ops.contains(&Operand::Move(Place::local(tmp)));
                    into.then_some(env.local)
                }
                _ => None,
            })
        })
    })
}

/// Whether the closure with the environment `env` is a value. Otherwise it
/// is one that is called at most once.
fn is_stored(f: &FirFn, env: Local) -> bool {
    let stmts = f.blocks.iter().flat_map(|bb| &bb.stmts);
    stmts.into_iter().any(|s| match &s.kind {
        StatementKind::Assign(_, Rvalue::Closure { env: e, .. }) => {
            *e == Operand::Move(Place::local(env))
        }
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use ferro_diag::SourceFile;
    use ferro_syntax::{Interner, parse};

    use super::*;
    use crate::init::LocalInit;

    fn lower(src: &str) -> (SourceFile, FirModule) {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        let fir = ferro_fir::lower_module(&m, &t, &interner);
        ferro_fir::validate(&fir).unwrap();
        (file, fir)
    }

    /// The E0301 errors for `src`: (primary line, "value moved here" line).
    fn errors(src: &str) -> Vec<(usize, usize)> {
        let (file, fir) = lower(src);
        let mut diags = Diagnostics::new();
        check(&fir, &mut diags);
        diags
            .iter()
            .map(|d| {
                assert_eq!(d.code, "E0301");
                let line = |primary: bool| {
                    let l = d.labels.iter().find(|l| l.primary == primary).unwrap();
                    file.line_col(l.span.lo).0
                };
                (line(true), line(false))
            })
            .collect()
    }

    const PRELUDE: &str = "type P struct { x: int }\nfn take(p: P) {}\n";

    /// `PRELUDE` followed by `body` as the body of `main`, which starts on
    /// line 4.
    fn main_errors(body: &str) -> Vec<(usize, usize)> {
        errors(&format!("{PRELUDE}fn main() {{\n{body}\n}}"))
    }

    /// The label messages of the errors for `main_errors(body)`.
    fn labels(body: &str) -> Vec<String> {
        let (_, fir) = lower(&format!("{PRELUDE}fn main() {{\n{body}\n}}"));
        let mut diags = Diagnostics::new();
        check(&fir, &mut diags);
        diags
            .iter()
            .flat_map(|d| &d.labels)
            .map(|l| l.message.clone())
            .collect()
    }

    #[test]
    fn straight_line_moves() {
        assert_eq!(
            main_errors("let p = P { x: 1 }\ntake(p)\ntake(p)"),
            [(6, 5)]
        );
        assert_eq!(
            main_errors("let p = P { x: 1 }\nlet q = p\nprintln(\"{:?}\", p)"),
            [(6, 5)]
        );
        // Reported once per variable.
        assert_eq!(
            main_errors("let p = P { x: 1 }\ntake(p)\ntake(p)\ntake(p)"),
            [(6, 5)]
        );
        // Copy values are never moved.
        assert_eq!(
            main_errors("let t = (1, 2)\nlet u = t\nprintln(\"{:?}\", t)"),
            []
        );
        // Assigning a new value makes the variable usable again.
        assert_eq!(
            main_errors("var p = P { x: 1 }\ntake(p)\np = P { x: 2 }\ntake(p)"),
            []
        );
        // Assigning a field of a moved value is a use.
        assert_eq!(
            main_errors("var p = P { x: 1 }\ntake(p)\np.x = 2"),
            [(6, 5)]
        );
    }

    #[test]
    fn moves_are_flow_sensitive() {
        // Moved on one path only: fine until the paths join.
        assert_eq!(
            main_errors("let p = P { x: 1 }\nif true { take(p) } else { println(\"{:?}\", p) }"),
            []
        );
        assert_eq!(
            main_errors("let p = P { x: 1 }\nif true { take(p) }\nprintln(\"{:?}\", p)"),
            [(6, 5)]
        );
        // A move in a loop reaches the next iteration.
        assert_eq!(
            main_errors("let p = P { x: 1 }\nwhile true {\ntake(p)\n}"),
            [(6, 6)]
        );
        assert_eq!(
            labels("let p = P { x: 1 }\nwhile true {\ntake(p)\n}"),
            [
                "value used here after move",
                "value moved here, in an earlier iteration of the loop"
            ]
        );
        assert_eq!(
            labels("let p = P { x: 1 }\nlet t = (p, p)"),
            ["value used here after move", "value moved here"]
        );
        // ... unless the loop is left right after it.
        assert_eq!(
            main_errors("let p = P { x: 1 }\nloop {\ntake(p)\nbreak\n}"),
            []
        );
        // Code after `return` is never reached.
        assert_eq!(
            main_errors("let p = P { x: 1 }\ntake(p)\nreturn\ntake(p)"),
            []
        );
    }

    #[test]
    fn the_first_move_in_the_source_is_named() {
        let both = "if true {\ntake(p)\n} else {\ntake(p)\n}";
        assert_eq!(
            main_errors(&format!("let p = P {{ x: 1 }}\n{both}\ntake(p)")),
            [(10, 6)]
        );
        // The first of those that reach the use.
        assert_eq!(
            main_errors(&format!(
                "var p = P {{ x: 1 }}\ntake(p)\np = P {{ x: 2 }}\n{both}\ntake(p)"
            )),
            [(12, 8)]
        );
        // Both moves reach the first one around the loop.
        assert_eq!(
            main_errors("let p = P { x: 1 }\nloop {\nif true {\ntake(p)\ncontinue\n}\ntake(p)\n}"),
            [(7, 7)]
        );
    }

    /// The text under each label of the errors for `main_errors(body)`.
    fn labelled_text(body: &str) -> Vec<String> {
        let (file, fir) = lower(&format!("{PRELUDE}fn main() {{\n{body}\n}}"));
        let mut diags = Diagnostics::new();
        check(&fir, &mut diags);
        diags
            .iter()
            .flat_map(|d| &d.labels)
            .map(|l| file.text[l.span.lo as usize..l.span.hi as usize].to_string())
            .collect()
    }

    #[test]
    fn labels_point_at_the_operands() {
        // Not at the call, the literal or the statement around them.
        assert_eq!(
            labelled_text("let p = P { x: 1 }\ntake(p)\nprintln(\"{}\", p.x)"),
            ["p.x", "p"]
        );
        assert_eq!(
            labelled_text("let p = P { x: 1 }\nlet q = p\nlet t = (1, p)"),
            ["p", "p"]
        );
        assert_eq!(
            labelled_text("let p = P { x: 1 }\ntake(p)\nif p.x > 0 {}"),
            ["p.x", "p"]
        );
        assert_eq!(
            labelled_text("let p = P { x: 1 }\ntake(p)\nlet b = p.x == 1 && true"),
            ["p.x", "p"]
        );
    }

    #[test]
    fn patterns_consume_the_scrutinee() {
        let src = "type E enum { A(p: P), B }
type P struct { x: int }
fn f(e: E) {
    match e {
        A(p) => {}
        B => {}
    }
    match e { B => {}
 _ => {} }
}
fn g(e: E) {
    match e {
        A(_) => {}
        B => {}
    }
    match e { B => {}
 _ => {} }
}
fn main() {}";
        // A moving arm consumes `e` on its path; a non-moving match doesn't.
        assert_eq!(errors(src), [(8, 5)]);
    }

    #[test]
    fn entry_states() {
        let (_, fir) = lower(
            "type P struct { x: int }\nfn take(p: P) {}\nfn f(p: P, c: bool) -> P {\n if c { take(p) }\n P { x: 1 } }\nfn main() {}",
        );
        let f = &fir.fns[1];
        let analysis = InitAnalysis::compute(f);
        let entry = analysis.entry(BlockId(0)).unwrap();
        assert!(entry.local(Local(1)).maybe_init && !entry.local(Local(1)).maybe_uninit);
        assert!(entry.local(Local(0)).maybe_uninit);
        // Where the two paths join, `p` was moved on one of them.
        let join = (0..f.blocks.len() as u32)
            .map(BlockId)
            .filter(|&b| matches!(f.blocks[b.0 as usize].term, Terminator::Return))
            .find_map(|b| analysis.entry(b))
            .unwrap();
        let p = join.local(Local(1));
        assert_eq!(
            (p.maybe_init, p.maybe_uninit, p.moved_at.is_some()),
            (true, true, true)
        );
        // The return value is assigned in this block, after its entry.
        assert_eq!(
            join.local(Local(0)),
            LocalInit {
                maybe_init: false,
                maybe_uninit: true,
                moved_at: None
            }
        );
    }
}
