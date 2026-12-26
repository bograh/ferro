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
    let copy = if m.tcx.satisfies(decl.ty, Bound::Clone) {
        copy
    } else {
        // A type parameter, or a type with one inside.
        format!("add the bound `Clone` to its type parameter and {copy}")
    };
    // A move by the use itself, or after it in the source, reached it
    // around a loop. (A move inside the use, as in `(p, p)`, didn't.)
    let moved_label = if moved == used || moved.lo >= used.hi {
        "value moved here, in an earlier iteration of the loop"
    } else {
        "value moved here"
    };
    Diagnostic::error("E0301", format!("use of moved value `{name}`"))
        .primary(used, "value used here after move")
        .secondary(moved, moved_label)
        .note(format!(
            "`{name}` has type `{ty}`, which is moved, not copied"
        ))
        .hint(format!(
            "borrow it with `&{name}` instead of moving it, or {copy}"
        ))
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
