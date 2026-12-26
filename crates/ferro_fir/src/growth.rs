//! The growth check: a generic function that calls itself with ever
//! larger types would need endlessly many copies (E0242), as in
//! `fn f[T](x: T) { f(vec[x]) }`.
//!
//! It is a question about how type parameters flow into each other, not
//! about the calls a program makes, so a function is refused even if
//! nothing calls it. `ferro_sema::endless` answers the same question for
//! types.
//!
//! Generated code (drop glue, clones, comparisons) doesn't call functions
//! of the program yet. Once it does, those calls are edges here too, just
//! as they are work for `mono`.

use std::collections::{HashMap, HashSet};

use ferro_diag::{Diagnostic, Diagnostics, Span};
use ferro_sema::endless::{ParamEdge, endless_edges};

use crate::fir::*;

/// Reports each call that makes the instances of a function endless, once.
pub fn check(m: &FirModule, diags: &mut Diagnostics) {
    if !m.has_generics() {
        return;
    }
    // The methods of an `impl` block share its parameters, but each method
    // has its own values for them: `Stack[T].new` that is called with
    // `Vec[T]` from another method doesn't call itself.
    let mut numbers: HashMap<(usize, ParamId), u32> = HashMap::new();
    for (i, f) in m.fns.iter().enumerate() {
        for &p in &f.generics {
            let n = numbers.len() as u32;
            numbers.insert((i, p), n);
        }
    }
    let mut edges = vec![];
    // For each edge, the call it comes from: its span, the function it
    // calls, the type arguments and the index of the one that grows.
    let mut calls: Vec<(Span, &FirFn, &[Ty], usize)> = vec![];
    for (caller, f) in m.fns.iter().enumerate() {
        if f.generics.is_empty() {
            continue;
        }
        for bb in &f.blocks {
            if let Terminator::Call { callee, span, .. } = &bb.term
                && let Some((i, args)) = callee.function()
            {
                let callee = &m.fns[i];
                for (from, n, grows) in m.tcx.param_uses(args) {
                    edges.push(ParamEdge {
                        from: numbers[&(caller, from)],
                        to: numbers[&(i, callee.generics[n])],
                        grows,
                    });
                    calls.push((*span, callee, args, n));
                }
            }
        }
    }
    // A call can have several edges, and a match guard is lowered once for
    // each alternative of its pattern.
    let mut reported = HashSet::new();
    for i in endless_edges(&edges) {
        let (span, callee, args, n) = calls[i];
        if !reported.insert(span) {
            continue;
        }
        let arg = m.tcx.display(args[n]);
        let (name, param) = (&callee.name, &m.tcx.param(callee.generics[n]).name);
        diags.push(
            Diagnostic::error(
                "E0242",
                format!("this call of `{name}` needs endlessly many copies of it"),
            )
            .primary(
                span,
                format!("`{param}` of `{name}` is `{arg}` here, and larger each time around"),
            )
            .note("a generic function is compiled once for each type it is used with"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mono::tests::Program;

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
}
