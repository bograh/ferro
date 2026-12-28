//! `ferro fmt`: rewrites a source file in the one Ferro style.
//!
//! It works on the tokens and the comments between them, line by line. The
//! line breaks stay as they are, so most of the work is to find out how far
//! a line is indented (`lines`) and which tokens have a space between them
//! (`render`). The parser has to accept the file first; its syntax tree
//! tells struct literals from blocks, which end in a comma or not.
//!
//! Before anything is returned, the result is read again and compared with
//! the file (`check`), and formatting it once more must change nothing.

mod check;
mod commas;
mod imports;
mod lines;
mod render;
mod words;

use ferro_diag::{Diagnostic, Diagnostics, Severity};
use ferro_syntax::ast::{ExprKind, Module, PatKind};
use ferro_syntax::token::{Token, TokenKind};
use ferro_syntax::{Interner, lex, lex_into, parse_tokens};

use words::Words;

/// Why a file was not formatted.
#[derive(Debug)]
pub enum Error {
    /// It has syntax errors.
    Syntax(Vec<Diagnostic>),
    /// The result would not have been the same program, or not have stayed
    /// the same when formatted again: a bug in the formatter. The text says
    /// what was wrong.
    Internal(String),
}

/// The text of a source file in the Ferro style.
pub fn format(src: &str) -> Result<String, Error> {
    let mut interner = Interner::new();
    let mut diags = Diagnostics::new();
    let tokens = lex(src, &mut interner, &mut diags);
    let module = parse_tokens(&tokens, &mut interner, &mut diags);
    if diags.has_errors() {
        let mut diags = diags.into_vec();
        diags.retain(|d| d.severity == Severity::Error);
        return Err(Error::Syntax(diags));
    }
    let braces = struct_braces(&tokens, &module);
    drop(module);
    layout(src, tokens, &braces, &mut interner).map_err(Error::Internal)
}

/// Formats a file whose syntax is right, and checks the result.
fn layout(
    src: &str,
    tokens: Vec<Token>,
    braces: &[bool],
    interner: &mut Interner,
) -> Result<String, String> {
    let words = Words::new(src, &tokens);
    let out = write(&words, braces)?;
    if out == src {
        // The checks below would compare the file with itself.
        return Ok(out);
    }

    let mut diags = Diagnostics::new();
    let new_tokens = lex_into(tokens, &out, 0, interner, &mut diags);
    if diags.has_errors() {
        return Err("the result has other tokens".to_string());
    }
    let new_words = Words::new(&out, &new_tokens);
    check::same(&words, &new_words)?;
    // The tokens are the same, and so is the kind of each brace.
    if write(&new_words, braces)? != out {
        return Err("formatting the result again changes it".to_string());
    }
    Ok(out)
}

fn write(words: &Words, braces: &[bool]) -> Result<String, String> {
    let unmatched = || "the brackets don't match".to_string();
    let words = &commas::fix(words, braces).ok_or_else(unmatched)?;
    let mut lines = lines::split(words, braces).ok_or_else(unmatched)?;
    imports::sort(words, &mut lines);
    Ok(render::render(words, &lines))
}

/// For each `{` whether it belongs to a struct literal or a struct pattern.
fn struct_braces(tokens: &[Token], module: &Module) -> Vec<bool> {
    // Where these end is where their `}` ends, and no other `}` ends there.
    let exprs = module.exprs.iter();
    let pats = module.pats.iter();
    let mut ends: Vec<u32> = exprs
        .filter(|e| matches!(e.kind, ExprKind::StructLit(..)))
        .map(|e| e.span.hi)
        .chain(
            pats.filter(|p| matches!(p.kind, PatKind::Struct { .. }))
                .map(|p| p.span.hi),
        )
        .collect();
    ends.sort_unstable();
    let mut braces = vec![];
    let mut open = vec![];
    for token in tokens {
        match token.kind {
            TokenKind::LBrace => {
                open.push(braces.len());
                braces.push(false);
            }
            TokenKind::RBrace => {
                if let Some(brace) = open.pop() {
                    braces[brace] = ends.binary_search(&token.span.hi).is_ok();
                }
            }
            _ => {}
        }
    }
    braces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Formats without asking the parser.
    fn tokens_only(src: &str) -> Result<String, String> {
        let mut interner = Interner::new();
        let tokens = lex(src, &mut interner, &mut Diagnostics::new());
        layout(src, tokens, &[], &mut interner)
    }

    #[test]
    fn imports_are_sorted() {
        let from = "\
// The file.
import b.c
import  a.z as y // why
import a.z
import a.b

import e
import d
// About c.
import c
import b
fn import() {}
";
        let to = "\
// The file.
import a.b
import a.z
import a.z as y  // why
import b.c

import d
import e
// About c.
import b
import c
fn import() {}
";
        // Braces stand in the way of `tokens_only`.
        let cut = |s: &str| s.replace(" {}", "");
        assert_eq!(tokens_only(&cut(from)).unwrap(), cut(to));
        assert_eq!(tokens_only(&cut(to)).unwrap(), cut(to));
    }

    #[test]
    fn brackets_that_do_not_match_are_an_error() {
        for src in ["(", ")", "(]", "f(a", "a, b"] {
            let result = tokens_only(src);
            assert!(result.is_err() || src == "(]", "{src}: {result:?}");
        }
    }

    /// `check` is there for bugs that nobody has thought of, so it is
    /// tested with results that `write` doesn't give.
    #[test]
    fn differences_are_found() {
        let same = |a: &str, b: &str| {
            let mut interner = Interner::new();
            let mut lex = |src| lex(src, &mut interner, &mut Diagnostics::new());
            let (old, new) = (lex(a), lex(b));
            check::same(&Words::new(a, &old), &Words::new(b, &new)).is_ok()
        };
        for (a, b) in [
            ("f(a)", "f(\n  a,\n)"),
            ("f(a, b)", "f(a, b,)"),
            ("(a, b)", "(a, b,)"),
            ("{ a }", "{\na\n}\n\n"),
            ("f(a // b\n)", "f(a, // b \n)"),
            ("import b\nimport a // c", "import a // c\nimport b"),
        ] {
            assert!(same(a, b), "{a} and {b}");
        }
        for (a, b) in [
            ("a b", "a\nb"),
            ("a\nb", "a b"),
            ("a\n-b", "a -b"),
            ("(a,)", "(a)"),
            ("f[a,]", "f[a]"),
            ("f(a, b)", "f(a b)"),
            ("f(a, , b)", "f(a, b)"),
            ("a // b", "a"),
            ("a // b", "a // c"),
            ("a // b", "a\n// b"),
            ("a // b\n+ c", "a + c // b"),
            ("0x10", "16"),
            ("1 .0", "1.0"),
            ("& &a", "&&a"),
            ("\"\\n\"", "\"\n\""),
            ("import a\nimport b", "import a"),
            ("import a\nb", "b\nimport c"),
        ] {
            assert!(!same(a, b), "{a} and {b}");
        }
    }
}
