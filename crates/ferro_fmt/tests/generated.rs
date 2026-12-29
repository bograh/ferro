//! Formats thousands of programs with line breaks, spaces, comments and
//! commas in odd places. They are made from the `.fe` files of the
//! repository, by changing what stands between their tokens. Whatever still
//! parses must be formatted, and stay the same program with the same
//! comments.
//!
//! The seed is fixed. For a longer search with others:
//!
//! ```text
//! FERRO_FMT_CASES=100000 FERRO_FMT_SEED=7 cargo test --release -p ferro_fmt --test generated
//! ```

use std::path::{Path, PathBuf};

use ferro_diag::Diagnostics;
use ferro_fmt::{Error, format};
use ferro_syntax::token::{Token, TokenKind};
use ferro_syntax::{Interner, dump, lex, parse_tokens};

const CASES: usize = 2500;

/// xorshift64*
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }

    /// True once in `n` times.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// Every `.fe` file of the repository, apart from very long ones.
fn sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dirs = [
        "examples",
        "tests/run",
        "tests/fail",
        "web/src/snippets",
        "bench/compare/programs",
    ];
    let mut files = vec![];
    let mut dirs = dirs.map(|dir| root.join(dir)).to_vec();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "fe") {
                let text = std::fs::read_to_string(&path).unwrap();
                files.push((path, text));
            }
        }
    }
    files.retain(|(_, text)| text.len() < 12_000);
    files.sort();
    assert!(files.len() > 200, "only {} files", files.len());
    files
}

/// Adds imports in any order, and `pub` where it can stand.
fn with_packages(src: &str, rng: &mut Rng) -> String {
    let mut out = String::new();
    for _ in 0..rng.below(8) {
        let import = [
            "import text",
            "import app.text",
            "import app.text as t",
            "import app.b.c",
            "import a // why",
            "import a . b as\n  c",
            "import app.\n text",
            "import app\n .z",
            "import  import",
            "// see text",
            "",
        ][rng.below(11)];
        out.push_str(import);
        out.push('\n');
    }
    for line in src.split_inclusive('\n') {
        let item = ["fn ", "type ", "trait "];
        if item.iter().any(|i| line.starts_with(i)) && rng.one_in(2) {
            out.push_str(["pub ", "pub  ", "pub\t"][rng.below(3)]);
        }
        // The fields of structs and the methods of impls look like this.
        let inner = line.strip_prefix("    ").unwrap_or("");
        let field = inner.split_once(": ").is_some_and(|(name, ty)| {
            name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !ty.contains('=')
        });
        match (field || inner.starts_with("fn ")) && rng.one_in(4) {
            true => out.push_str(&format!("    pub {inner}")),
            false => out.push_str(line),
        }
    }
    out
}

/// The syntax tree as text, without positions; `None` after an error. The
/// imports are sorted.
fn tree(src: &str) -> Option<String> {
    let mut interner = Interner::new();
    let mut diags = Diagnostics::new();
    let tokens = lex(src, &mut interner, &mut diags);
    let module = parse_tokens(&tokens, &mut interner, &mut diags);
    if diags.has_errors() {
        return None;
    }
    let tree = dump::dump_module(&module, &interner);
    let (mut imports, rest): (Vec<&str>, Vec<&str>) =
        tree.lines().partition(|l| l.starts_with("(import "));
    imports.sort();
    Some([imports, rest].concat().join("\n"))
}

fn tokens(src: &str) -> Vec<Token> {
    lex(src, &mut Interner::new(), &mut Diagnostics::new())
}

/// The comments of a file, found without the lexer.
fn comments(src: &str) -> Vec<&str> {
    let bytes = src.as_bytes();
    let mut found = vec![];
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'\'' => {
                i += if bytes[i + 1] == b'\\' { 3 } else { 2 };
                while bytes[i] != b'\'' {
                    i += 1;
                }
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let len = src[i..].find('\n').unwrap_or(src.len() - i);
                found.push(src[i..i + len].trim_end());
                i += len;
            }
            _ => i += 1,
        }
    }
    found
}

/// The lines that hold more than spaces.
fn full_lines(src: &str) -> usize {
    src.split('\n').filter(|l| !l.trim().is_empty()).count()
}

/// Whether a line break between these two tokens ends nothing.
fn may_break(prev: &TokenKind, next: &TokenKind) -> bool {
    use TokenKind::*;
    prev.continues_line() || matches!(next, Dot | RParen | RBracket | RBrace | Eof)
}

/// Writes a file again with other spaces, and if `lines` also with other
/// line breaks, comments and commas. Most changes are at places where they
/// mean nothing; `wild` ones are anywhere, and often give a syntax error.
fn vary(src: &str, rng: &mut Rng, lines: bool) -> String {
    let tokens = tokens(src);
    let tokens: Vec<&Token> = tokens
        .iter()
        .filter(|t| t.kind != TokenKind::Newline)
        .collect();
    let often = 2 + rng.below(30);
    let wild = rng.below(3) * 20;
    let crlf = lines && rng.one_in(8);
    let mut out = String::new();
    let mut end = 0;
    let mut prev = &TokenKind::Semi;
    for token in tokens {
        let gap = &src[end..token.span.lo as usize];
        let text = &src[token.span.lo as usize..token.span.hi as usize];
        end = token.span.hi as usize;
        let next = &token.kind;
        // Most braces are blocks, where a comma is an error.
        let comma = match next {
            TokenKind::RParen | TokenKind::RBracket => often * 2,
            TokenKind::RBrace => often * 50,
            _ => usize::MAX,
        };
        let empty = matches!(prev, TokenKind::LParen | TokenKind::Comma);
        if lines && !empty && rng.one_in(comma) {
            out.push(',');
        }
        let anywhere = wild > 0 && rng.one_in(wild * 20);
        let joins = may_break(prev, next) || anywhere;
        if lines && rng.one_in(often) && (may_break(prev, next) || gap.contains('\n') || anywhere) {
            for _ in 0..1 + rng.below(3) {
                match rng.below(5) {
                    0 => out.push('\n'),
                    1 => out.push_str("\n\n\n"),
                    2 => out.push_str("// see \"that\"\t \n"),
                    3 => out.push_str("\n  //x, y)\n"),
                    _ => out.push_str(" \t//\n"),
                }
            }
        } else if lines && gap.contains('\n') && joins && rng.one_in(often) && !gap.contains('/') {
            // Joins two lines.
            out.push(' ');
        } else if !gap.contains('\n') && rng.one_in(3) {
            let glue = |c: Option<char>| c.is_none_or(|c| !"()[]{},:;?\"".contains(c));
            match rng.below(3) {
                0 if glue(out.chars().last()) && glue(text.chars().next()) => out.push_str(gap),
                0 => {}
                1 if gap.is_empty() && !anywhere && matches!(prev, TokenKind::Dot) => {}
                1 => out.push_str("  "),
                _ => out.push('\t'),
            }
        } else if gap.contains('\n') && !lines {
            // The same lines, with other spaces around them.
            for line in gap.split_inclusive('\n') {
                out.push_str(["", " ", "\t", "      "][rng.below(4)]);
                out.push_str(line);
            }
        } else {
            out.push_str(gap);
        }
        // Drops some commas.
        if !(lines && *next == TokenKind::Comma && rng.one_in(often * 200)) {
            out.push_str(text);
        }
        prev = next;
    }
    match crlf {
        true => out.replace('\n', "\r\n"),
        false => out,
    }
}

/// Formats `src` and checks everything that has to hold. Returns whether it
/// was a program.
fn check(src: &str) -> Result<bool, String> {
    let before = tree(src);
    let out = match (format(src), &before) {
        (Ok(out), Some(_)) => out,
        (Err(Error::Syntax(_)), None) => return Ok(false),
        (Err(Error::Internal(e)), _) => return Err(format!("internal error: {e}")),
        _ => return Err("the parser and the formatter disagree".to_string()),
    };
    if tree(&out) != before {
        return Err(format!("another syntax tree:\n{out}"));
    }
    let (mut old, mut new) = (comments(src), comments(&out));
    if src.contains("import") {
        // They can go with an import.
        old.sort();
        new.sort();
    }
    if new != old {
        return Err(format!("other comments:\n{out}"));
    }
    if full_lines(&out) != full_lines(src) {
        return Err(format!("another number of lines:\n{out}"));
    }
    if format(&out).ok().as_ref() != Some(&out) {
        return Err(format!("not stable:\n{out}"));
    }
    if !out.is_empty() && (!out.ends_with('\n') || out.ends_with("\n\n")) {
        return Err(format!("a wrong end:\n{out}"));
    }
    Ok(true)
}

/// Runs `f` for `CASES` seeds, on several threads with enough stack for the
/// parser. `f` returns whether the case was a program.
fn for_cases(divide: usize, f: impl Fn(&mut Rng) -> bool + Sync) {
    let var = |name| std::env::var(name).ok().and_then(|v| v.parse().ok());
    let cases = var("FERRO_FMT_CASES").unwrap_or(CASES) / divide;
    let seed = var("FERRO_FMT_SEED").unwrap_or(1) as u64;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let programs = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let worker = || {
                loop {
                    let case = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if case >= cases {
                        break;
                    }
                    let mut rng = Rng((seed << 32) + case as u64 * 2 + 1);
                    rng.below(2);
                    if f(&mut rng) {
                        programs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            };
            std::thread::Builder::new()
                .stack_size(256 << 20)
                .spawn_scoped(scope, worker)
                .unwrap();
        }
    });
    // Otherwise this test would test less than it says.
    let programs = programs.into_inner();
    assert!(
        programs * 2 > cases,
        "only {programs} of {cases} cases were programs"
    );
}

#[test]
fn odd_programs_stay_the_same() {
    let sources = sources();
    for_cases(1, |rng| {
        let (path, src) = &sources[rng.below(sources.len())];
        let src = match rng.one_in(2) {
            true => vary(&with_packages(src, rng), rng, true),
            false => vary(src, rng, true),
        };
        check(&src).unwrap_or_else(|e| panic!("from {}: {e}\n---- from:\n{src}", path.display()))
    });
}

/// Spaces decide nothing: with others, the result is the same.
#[test]
fn spaces_make_no_difference() {
    let sources = sources();
    for_cases(5, |rng| {
        let (path, src) = &sources[rng.below(sources.len())];
        let src = with_packages(src, rng);
        let Ok(want) = format(&src) else { return false };
        let varied = vary(&src, rng, false);
        match format(&varied) {
            Ok(got) if got == want => true,
            got => panic!("{}: {got:?}\n---- from:\n{varied}", path.display()),
        }
    });
}
