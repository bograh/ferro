//! Panics with a message that shows values, and the text of a condition.
//!
//! Such a message takes many calls to write. It is done by a function of its
//! own, one for each message and types of its values, which gets the values:
//! so code that never panics isn't slower or much larger because it could.

use std::collections::HashMap;
use std::fmt::Write;

use ferro_diag::Diagnostics;
use ferro_fir::*;
use ferro_syntax::Interner;
use ferro_syntax::lexer::lex;
use ferro_syntax::token::TokenKind;

use crate::dyn_::dyn_type;
use crate::types::c_type;
use crate::{drop_strings, reachable, user_strings, write_pieces};

/// The functions that write a message and end the program: the number of
/// each, by the pieces of the message and the types of the values.
pub(crate) struct PanicFns {
    known: HashMap<(Vec<FmtPiece>, Vec<Ty>), usize>,
}

impl PanicFns {
    /// Emits one for every such panic that the program can reach.
    pub(crate) fn emit(m: &FirModule, out: &mut String) -> PanicFns {
        let mut known = HashMap::new();
        for f in &m.fns {
            let reachable = reachable(f);
            for (bb, _) in f.blocks.iter().zip(reachable).filter(|(_, r)| *r) {
                let Terminator::Call { callee, args, .. } = &bb.term else {
                    continue;
                };
                let Callee::Panic {
                    message: PanicMessage::Format(pieces),
                } = callee
                else {
                    continue;
                };
                if args.is_empty() {
                    continue;
                }
                let tys: Vec<Ty> = args.iter().map(|a| f.operand_ty(&m.tcx, a)).collect();
                let n = known.len();
                known
                    .entry((pieces.clone(), tys))
                    .or_insert_with_key(|(pieces, tys)| {
                        emit_fn(m, n, pieces, tys, out);
                        n
                    });
            }
        }
        PanicFns { known }
    }

    /// The name of the function for `pieces` with values of the types `tys`.
    /// It takes the location and the values.
    pub(crate) fn name(&self, pieces: &[FmtPiece], tys: Vec<Ty>) -> String {
        fn_name(self.known[&(pieces.to_vec(), tys)])
    }
}

fn fn_name(n: usize) -> String {
    format!("ferro_panic{n}")
}

fn emit_fn(m: &FirModule, n: usize, pieces: &[FmtPiece], tys: &[Ty], out: &mut String) {
    let mut params = String::new();
    let mut values = vec![];
    for (i, &ty) in tys.iter().enumerate() {
        // `*b` for a `Box[dyn T]` is what stands for it in C.
        let c_ty = match m.tcx.dyn_of(ty) {
            Some(_) => dyn_type(ty),
            None => c_type(m, ty),
        };
        let _ = write!(params, ", {c_ty} a{i}");
        values.push((format!("a{i}"), ty));
    }
    let _ = writeln!(
        out,
        "static _Noreturn FERRO_COLD void {}(const char *loc{params}) {{",
        fn_name(n)
    );
    let _ = writeln!(out, "    ferro_buf ferro_b;");
    let strings = user_strings(m, pieces, &values, out);
    let _ = writeln!(out, "    ferro_panic_start(&ferro_b, loc);");
    write_pieces(m, "&ferro_b", pieces, &values, &strings, out);
    drop_strings(&strings, out);
    let _ = writeln!(out, "    ferro_panic_end(&ferro_b);\n}}");
}

/// The condition of an `assert` for its message, on one line. `written` is
/// the argument in its parentheses. A comment goes away, and a line break
/// becomes a space, or nothing next to a bracket or before a `.`: a line is
/// broken there only to keep it short.
pub(crate) fn condition(written: &str) -> String {
    use TokenKind::*;
    // The parser had no errors in it, so neither has the lexer.
    let mut tokens = lex(written, &mut Interner::new(), &mut Diagnostics::new());
    tokens.retain(|t| !matches!(t.kind, Newline | Eof));
    let mut tokens = &tokens[1..tokens.len() - 1];
    if let [rest @ .., comma] = tokens
        && comma.kind == Comma
    {
        tokens = rest;
    }
    let mut out = String::new();
    for (i, t) in tokens.iter().enumerate() {
        if let Some(last) = i.checked_sub(1).map(|i| &tokens[i]) {
            let gap = &written[last.span.hi as usize..t.span.lo as usize];
            let glued = matches!(last.kind, LParen | LBracket)
                || matches!(t.kind, RParen | RBracket | Dot | Comma);
            match gap.contains('\n') {
                false => out.push_str(gap),
                true if glued => {}
                true => out.push(' '),
            }
        }
        let text = &written[t.span.lo as usize..t.span.hi as usize];
        // Only a string literal can have a line break in it.
        out.push_str(&text.replace('\r', "\\r").replace('\n', "\\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_on_one_line() {
        let cases = [
            ("(x > 0)", "x > 0"),
            ("( (a + b)*c == 2 )", "(a + b)*c == 2"),
            ("(!(a  &&  b),)", "!(a  &&  b)"),
            ("(\n    a // one\n        && b, // two\n)", "a && b"),
            ("(a &&\r\n    b\r\n)", "a && b"),
            ("(v\n    .first()\n    .is_some())", "v.first().is_some()"),
            ("(f(\n    1,\n    [\n        2\n    ],\n))", "f(1, [2],)"),
            ("(s == \"// a\nb\")", "s == \"// a\\nb\""),
            ("(c == '\"' && f(\"é\"))", "c == '\"' && f(\"é\")"),
            (
                "(if a {\n    b\n} else {\n    c\n})",
                "if a { b } else { c }",
            ),
        ];
        for (written, text) in cases {
            assert_eq!(condition(written), text);
        }
    }
}
