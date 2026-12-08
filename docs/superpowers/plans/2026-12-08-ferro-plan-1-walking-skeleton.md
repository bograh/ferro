# Ferro Plan 1: Walking Skeleton Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a `ferro` compiler, written in Rust, that compiles a small subset of Ferro (`int`/`bool`/`()`, functions, `let`/`var`, `if`/`while`/`loop`, `print`/`println`/`panic`) to C and then to a native executable. The pipeline is lexer → parser → type checker → FIR → C codegen → `cc`.

**Architecture:** A Cargo workspace with one crate per compiler stage, as in spec §3: `ferro_diag`, `ferro_syntax`, `ferro_sema`, `ferro_fir`, `ferro_codegen_c`, `ferro_runtime`, `ferro_driver` (the `ferro` binary) and `ferro_tests` (integration harness). The AST is arena-allocated and referred to by `ExprId`. Sema writes its results into side tables (`Tables`) keyed by `ExprId`. FIR is a MIR-like control-flow graph per function, and C codegen emits one label per basic block plus `goto`.

**Tech Stack:** Rust 2024 edition (developed against rustc 1.99), no third-party crates, and a C11 compiler (`cc`, i.e. gcc or clang; `tcc` is used for debug builds when it is on `PATH`).

**Where this fits:** The v0.1 spec (`docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md`) is delivered as five plans, each ending with a working compiler:

| Plan | Delivers |
|---|---|
| **1 (this)** | The walking skeleton: every compiler stage end to end, with scalar types only |
| 2 | Structs, enums, `match` (exhaustiveness checking), tuples, `impl` methods, all integer widths, `f64`, `char` |
| 3 | Ownership: moves, the borrowck dataflow (E0301–E0310), `&`/`&mut` parameters, `Box`, drop elaboration |
| 4 | `String`, `Vec`, `Option`/`Result`, `?`, `for` loops, the built-in library (§2.9) |
| 5 | The v0.1 example programs and done criteria, coloured diagnostics, the compile-speed benchmark |

## Global Constraints

- The crate layout and names are exactly the ones in spec §3. Workspace members are picked up with the glob `crates/*`.
- Source files use the `.fe` extension. The CLI is `ferro run|build|check <file.fe>` with flags `--release`, `--emit=c`, `--timings`, `--cc=<path>` and `-o <path>`.
- Error code ranges: E00xx lexing, E01xx parsing, E02xx resolution and types, E03xx ownership (Plan 3), E04xx patterns (Plan 2). E0199 and E0299 mean "not supported yet".
- Panics print `panic at <file>:<line>:<col>: <message>` to stderr and exit with code 101. An internal compiler error exits with code 101 and never writes a binary.
- Debug builds panic on integer overflow and release builds wrap. Division or remainder by zero always panics.
- No third-party Rust dependencies in Plan 1. Tests compare exact strings.
- `cargo clippy --workspace --all-targets` and `cargo fmt --all -- --check` must be clean at every commit.
- Generated C must compile with `-std=c11` and run cleanly under `-fsanitize=address,undefined`.

**Deviations from the spec, all deliberate:** (1) Parser tests use a hand-written S-expression dump (`ferro_syntax::dump`) instead of `insta` snapshots, which keeps the project free of dependencies and the expected values visible in the plan. (2) Sema's "typed HIR" takes the form of `Tables` side tables over the AST rather than a separate tree. (3) Coloured terminal output arrives in Plan 5.

## File Structure

```
Cargo.toml                         workspace manifest
.gitignore
crates/
  ferro_diag/src/      lib.rs span.rs source.rs diagnostic.rs render.rs
  ferro_syntax/src/    lib.rs symbol.rs token.rs lexer.rs ast.rs dump.rs parser.rs
  ferro_sema/src/      lib.rs ty.rs format.rs tables.rs check.rs
  ferro_fir/src/       lib.rs fir.rs lower.rs pretty.rs
  ferro_runtime/       src/lib.rs  c/ferro_rt.h  c/ferro_rt.c
  ferro_codegen_c/src/ lib.rs
  ferro_driver/src/    lib.rs (pipeline API)  main.rs (CLI)
  ferro_tests/         src/lib.rs (empty)  tests/harness.rs
tests/
  run/*.fe     programs that must compile, run, and print the `// expect:` block
  fail/*.fe    programs that must fail with the `// error: CODE @ LINE` annotations
```

---
### Task 1: Workspace and `ferro_diag` (spans, source files, diagnostics)

Sets up the Cargo workspace and the diagnostics crate that every other stage reports errors through.

**Files:**
- Create: `Cargo.toml`
- Create: `.gitignore`
- Create: `crates/ferro_diag/Cargo.toml`
- Create: `crates/ferro_diag/src/lib.rs`
- Create: `crates/ferro_diag/src/span.rs`
- Create: `crates/ferro_diag/src/source.rs`
- Create: `crates/ferro_diag/src/diagnostic.rs`
- Create: `crates/ferro_diag/src/render.rs`

**Interfaces:**
- Consumes: nothing
- Produces:
  - `Span { lo: u32, hi: u32 }`, with `Span::new(lo, hi)` and `span.to(other) -> Span`
  - `SourceFile::new(name, text)`, with `.name`, `.text`, `line_col(pos) -> (line, col)` (1-based, columns counted in chars), `line_text(line) -> &str` and `location(pos) -> String` (`"name:line:col"`)
  - `Diagnostic::error(code: &'static str, msg)` and `Diagnostic::warning(..)`, with the builder methods `.primary(span, msg)`, `.secondary(span, msg)`, `.note(msg)` and `.hint(msg)`, and `primary_span() -> Option<Span>`. Public fields: `severity`, `code`, `message`, `labels`, `notes`, `hints`.
  - `Severity::{Error, Warning}` and `Label { span, message, primary }`
  - `Diagnostics`, with `new()`, `push(d)`, `has_errors()`, `iter()` and `into_vec()`
  - `render(&Diagnostic, &SourceFile) -> String` (output in rustc's style)

- [ ] **Step 1: Write the failing tests**

Create each file below containing **only** its test module for now. The implementation goes above it in a later step.

`crates/ferro_diag/src/span.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_covers_both() {
        assert_eq!(Span::new(4, 6).to(Span::new(1, 2)), Span::new(1, 6));
    }
}
```

`crates/ferro_diag/src/source.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_and_text() {
        let f = SourceFile::new("a.fe", "ab\ncdé\n\nx");
        assert_eq!(f.line_col(0), (1, 1));
        assert_eq!(f.line_col(1), (1, 2));
        assert_eq!(f.line_col(3), (2, 1));
        assert_eq!(f.line_col(7), (2, 4)); // after the 2-byte 'é'
        assert_eq!(f.line_col(8), (3, 1));
        assert_eq!(f.line_col(9), (4, 1));
        assert_eq!(f.line_text(2), "cdé");
        assert_eq!(f.line_text(3), "");
        assert_eq!(f.line_text(4), "x");
        assert_eq!(f.location(3), "a.fe:2:1");
    }
}
```

`crates/ferro_diag/src/render.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Span;

    #[test]
    fn renders_primary_and_secondary_labels() {
        let src = "fn main() {\n    let c = 1\n    let d = c\n    println(c)\n}\n";
        let file = SourceFile::new("main.fe", src);
        let moved = src.find("= c").unwrap() as u32 + 2;
        let used = src.find("println(c)").unwrap() as u32 + 8;
        let d = Diagnostic::error("E0301", "use of moved value `c`")
            .primary(Span::new(used, used + 1), "used after move")
            .secondary(Span::new(moved, moved + 1), "value moved here")
            .hint("use `c.clone()` if you need two copies");
        let expected = "\
error[E0301]: use of moved value `c`
 --> main.fe:4:13
  |
3 |     let d = c
  |             - value moved here
4 |     println(c)
  |             ^ used after move
  = hint: use `c.clone()` if you need two copies
";
        assert_eq!(render(&d, &file), expected);
    }

    #[test]
    fn renders_without_labels() {
        let file = SourceFile::new("main.fe", "");
        let d = Diagnostic::error("E0211", "no `main` function").note("every program needs one");
        assert_eq!(
            render(&d, &file),
            "error[E0211]: no `main` function\n  = note: every program needs one\n"
        );
    }
}
```

Then create the manifests and module roots, so the crate is wired up and the tests can be compiled:

`Cargo.toml`:

```toml
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
version = "0.1.0"
edition = "2024"
license = "MIT OR Apache-2.0"

[workspace.dependencies]
ferro_diag = { path = "crates/ferro_diag" }
ferro_syntax = { path = "crates/ferro_syntax" }
ferro_sema = { path = "crates/ferro_sema" }
ferro_fir = { path = "crates/ferro_fir" }
ferro_codegen_c = { path = "crates/ferro_codegen_c" }
ferro_runtime = { path = "crates/ferro_runtime" }
ferro_driver = { path = "crates/ferro_driver" }
```

`.gitignore`:

```
/target
*.c.out
```

`crates/ferro_diag/Cargo.toml`:

```toml
[package]
name = "ferro_diag"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
```

`crates/ferro_diag/src/lib.rs`:

```rust
//! Spans, source files and diagnostics shared by every compiler stage.

mod diagnostic;
mod render;
mod source;
mod span;

pub use diagnostic::{Diagnostic, Diagnostics, Label, Severity};
pub use render::render;
pub use source::SourceFile;
pub use span::Span;
```

- [ ] **Step 2: Run the tests and confirm they fail**

Run: `cargo test -p ferro_diag`
Expected: FAIL (compile errors: `Span`, `SourceFile`, `Diagnostic` and `render` are not defined yet).

- [ ] **Step 3: Write the implementation**

`crates/ferro_diag/src/span.rs` (everything above the test module):

```rust
/// A half-open byte range `[lo, hi)` into a single source file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub lo: u32,
    pub hi: u32,
}

impl Span {
    pub fn new(lo: u32, hi: u32) -> Span {
        debug_assert!(lo <= hi, "span lo {lo} > hi {hi}");
        Span { lo, hi }
    }

    /// The smallest span covering both `self` and `other`.
    pub fn to(self, other: Span) -> Span {
        Span {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
        }
    }
}
```

`crates/ferro_diag/src/source.rs` (everything above the test module):

```rust
/// One source file plus a precomputed line index.
#[derive(Debug)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
    line_starts: Vec<u32>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> SourceFile {
        let text = text.into();
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i as u32 + 1);
            }
        }
        SourceFile {
            name: name.into(),
            text,
            line_starts,
        }
    }

    /// 1-based `(line, column)` of a byte offset. Columns count chars, not bytes.
    pub fn line_col(&self, pos: u32) -> (usize, usize) {
        let line_idx = match self.line_starts.binary_search(&pos) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let start = self.line_starts[line_idx] as usize;
        let pos = (pos as usize).min(self.text.len());
        let col = self.text[start..pos].chars().count() + 1;
        (line_idx + 1, col)
    }

    /// Text of a 1-based line without its line terminator.
    pub fn line_text(&self, line: usize) -> &str {
        let start = self.line_starts[line - 1] as usize;
        let end = self
            .line_starts
            .get(line)
            .map(|&e| e as usize)
            .unwrap_or(self.text.len());
        self.text[start..end].trim_end_matches(['\n', '\r'])
    }

    /// `name:line:col` for a byte offset, as used in panic messages.
    pub fn location(&self, pos: u32) -> String {
        let (line, col) = self.line_col(pos);
        format!("{}:{}:{}", self.name, line, col)
    }
}
```

`crates/ferro_diag/src/diagnostic.rs`:

```rust
use crate::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug)]
pub struct Label {
    pub span: Span,
    pub message: String,
    pub primary: bool,
}

/// A user-facing compiler message, e.g. `error[E0202]: mismatched types`.
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub labels: Vec<Label>,
    pub notes: Vec<String>,
    pub hints: Vec<String>,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>) -> Diagnostic {
        Diagnostic::new(Severity::Error, code, message.into())
    }

    pub fn warning(code: &'static str, message: impl Into<String>) -> Diagnostic {
        Diagnostic::new(Severity::Warning, code, message.into())
    }

    fn new(severity: Severity, code: &'static str, message: String) -> Diagnostic {
        Diagnostic {
            severity,
            code,
            message,
            labels: vec![],
            notes: vec![],
            hints: vec![],
        }
    }

    pub fn primary(mut self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: true,
        });
        self
    }

    pub fn secondary(mut self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.labels.push(Label {
            span,
            message: message.into(),
            primary: false,
        });
        self
    }

    pub fn note(mut self, message: impl Into<String>) -> Diagnostic {
        self.notes.push(message.into());
        self
    }

    pub fn hint(mut self, message: impl Into<String>) -> Diagnostic {
        self.hints.push(message.into());
        self
    }

    pub fn primary_span(&self) -> Option<Span> {
        self.labels.iter().find(|l| l.primary).map(|l| l.span)
    }
}

/// Collects diagnostics from all stages.
#[derive(Debug, Default)]
pub struct Diagnostics {
    list: Vec<Diagnostic>,
}

impl Diagnostics {
    pub fn new() -> Diagnostics {
        Diagnostics::default()
    }

    pub fn push(&mut self, d: Diagnostic) {
        self.list.push(d);
    }

    pub fn has_errors(&self) -> bool {
        self.list.iter().any(|d| d.severity == Severity::Error)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Diagnostic> {
        self.list.iter()
    }

    pub fn into_vec(self) -> Vec<Diagnostic> {
        self.list
    }
}
```

`crates/ferro_diag/src/render.rs` (everything above the test module):

```rust
use std::fmt::Write;

use crate::{Diagnostic, Label, Severity, SourceFile};

/// Render a diagnostic in rustc style:
///
/// ```text
/// error[E0201]: cannot find value `x` in this scope
///  --> main.fe:2:5
///   |
/// 2 |     x
///   |     ^ not found
/// ```
pub fn render(d: &Diagnostic, file: &SourceFile) -> String {
    let mut out = String::new();
    let severity = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let _ = writeln!(out, "{severity}[{}]: {}", d.code, d.message);

    let mut labels: Vec<&Label> = d.labels.iter().collect();
    labels.sort_by_key(|l| (l.span.lo, !l.primary));
    let max_line = labels
        .iter()
        .map(|l| file.line_col(l.span.lo).0)
        .max()
        .unwrap_or(1);
    let width = max_line.to_string().len();
    let pad = " ".repeat(width);

    if let Some(main) = d.labels.iter().find(|l| l.primary).or(d.labels.first()) {
        let (line, col) = file.line_col(main.span.lo);
        let _ = writeln!(out, "{pad}--> {}:{line}:{col}", file.name);
        let _ = writeln!(out, "{pad} |");
        for label in labels {
            let (line, col) = file.line_col(label.span.lo);
            let text = file.line_text(line);
            let _ = writeln!(out, "{line:>width$} | {text}");
            let (end_line, end_col) = file.line_col(label.span.hi);
            let len = if end_line == line {
                end_col.saturating_sub(col).max(1)
            } else {
                text.chars().count().saturating_sub(col - 1).max(1)
            };
            let marker = if label.primary { "^" } else { "-" }.repeat(len);
            let message = if label.message.is_empty() {
                String::new()
            } else {
                format!(" {}", label.message)
            };
            let _ = writeln!(out, "{pad} | {}{marker}{message}", " ".repeat(col - 1));
        }
    }
    for note in &d.notes {
        let _ = writeln!(out, "{pad} = note: {note}");
    }
    for hint in &d.hints {
        let _ = writeln!(out, "{pad} = hint: {hint}");
    }
    out
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p ferro_diag && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: `test result: ok. 4 passed`, with no clippy warnings and no formatting changes.

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock .gitignore Cargo.toml crates/ferro_diag
git commit -m "feat(diag): workspace, spans, source files and diagnostic rendering"
```

---

### Task 2: Lexer (`ferro_syntax`: symbols, tokens, newline rules)

Turns source text into tokens. Ferro has no mandatory semicolons, so the lexer decides which line breaks end a statement (spec §2.2).

**Files:**
- Create: `crates/ferro_syntax/Cargo.toml`
- Create: `crates/ferro_syntax/src/lib.rs`
- Create: `crates/ferro_syntax/src/symbol.rs`
- Create: `crates/ferro_syntax/src/token.rs`
- Create: `crates/ferro_syntax/src/lexer.rs`

**Interfaces:**
- Consumes: `ferro_diag::{Diagnostic, Diagnostics, Span}` (Task 1)
- Produces:
  - `Symbol(pub u32)` and `Interner`, with `new()`, `intern(&str) -> Symbol` and `get(Symbol) -> &str`
  - `TokenKind` (every keyword and punctuation token in spec §2.2, plus `Ident(Symbol)`, `Int(u64)`, `Float(f64)`, `Char(char)`, `Str(String)`, `Newline` and `Eof`), with `keyword(&str)`, `continues_line()` and `describe() -> String`
  - `Token { kind, span }`
  - `lexer::lex(src, &mut Interner, &mut Diagnostics) -> Vec<Token>`. The result always ends with `Eof`. Errors reported: E0001 (bad character), E0002 (unterminated string), E0003 (integer too large), E0004 (bad escape), E0005 (bad char literal), E0006 (bad number).

- [ ] **Step 1: Write the failing tests**

Create each file below containing **only** its test module for now. The implementation goes above it in a later step.

`crates/ferro_syntax/src/symbol.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_is_stable() {
        let mut i = Interner::new();
        let a = i.intern("foo");
        let b = i.intern("bar");
        assert_eq!(i.intern("foo"), a);
        assert_ne!(a, b);
        assert_eq!(i.get(b), "bar");
    }
}
```

`crates/ferro_syntax/src/lexer.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::*;

    fn kinds(src: &str) -> (Vec<TokenKind>, Vec<&'static str>) {
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let toks = lex(src, &mut interner, &mut diags);
        let codes = diags.iter().map(|d| d.code).collect();
        (toks.into_iter().map(|t| t.kind).collect(), codes)
    }

    fn ok(src: &str) -> Vec<TokenKind> {
        let (k, codes) = kinds(src);
        assert!(codes.is_empty(), "unexpected errors {codes:?}");
        k
    }

    #[test]
    fn keywords_idents_and_punct() {
        assert_eq!(
            ok("fn main() -> int { x += 1 }"),
            vec![
                Fn,
                ident(0),
                LParen,
                RParen,
                Arrow,
                ident(1),
                LBrace,
                ident(2),
                PlusEq,
                Int(1),
                RBrace,
                Eof
            ]
        );
        assert_eq!(
            ok("a..=b == c != d"),
            vec![
                ident(0),
                DotDotEq,
                ident(1),
                EqEq,
                ident(2),
                Ne,
                ident(3),
                Eof
            ]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            ok("1_000 0xff 0b101 0o17"),
            vec![Int(1000), Int(255), Int(5), Int(15), Eof]
        );
        assert_eq!(
            ok("1.5 2e3 1e-2"),
            vec![Float(1.5), Float(2000.0), Float(0.01), Eof]
        );
        assert_eq!(ok("0..10"), vec![Int(0), DotDot, Int(10), Eof]);
        assert_eq!(kinds("99999999999999999999").1, vec!["E0003"]);
    }

    #[test]
    fn strings_and_chars() {
        assert_eq!(ok(r#""a\n\"b\u{e9}""#), vec![Str("a\n\"bé".into()), Eof]);
        assert_eq!(ok(r"'x' '\n'"), vec![Char('x'), Char('\n'), Eof]);
        assert_eq!(kinds("\"abc").1, vec!["E0002"]);
        assert_eq!(kinds(r#""\q""#).1, vec!["E0004"]);
        assert_eq!(kinds("'ab'").1, vec!["E0005"]);
        assert_eq!(kinds("$").1, vec!["E0001"]);
    }

    #[test]
    fn newline_rules() {
        // A newline after a complete expression ends the statement.
        assert_eq!(ok("a\nb"), vec![ident(0), Newline, ident(1), Eof]);
        // Blank lines and comments collapse to one Newline.
        assert_eq!(
            ok("a\n\n// hi\n\nb"),
            vec![ident(0), Newline, ident(1), Eof]
        );
        // Trailing binary operator or comma continues the line.
        assert_eq!(ok("a +\nb"), vec![ident(0), Plus, ident(1), Eof]);
        assert_eq!(ok("f(a,\nb)").iter().filter(|k| **k == Newline).count(), 0);
        // Next line starting with `.` continues (method chains), `..` does not.
        assert_eq!(ok("a\n  .b"), vec![ident(0), Dot, ident(1), Eof]);
        assert_eq!(ok("a\n..b"), vec![ident(0), Newline, DotDot, ident(1), Eof]);
        // No leading Newline at the start of a file.
        assert_eq!(ok("\n\na"), vec![ident(0), Eof]);
    }

    fn ident(n: u32) -> TokenKind {
        Ident(crate::Symbol(n))
    }
}
```

Then create the manifests and module roots, so the crate is wired up and the tests can be compiled:

`crates/ferro_syntax/Cargo.toml`:

```toml
[package]
name = "ferro_syntax"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
ferro_diag.workspace = true
```

`crates/ferro_syntax/src/lib.rs`:

```rust
//! Lexer, AST and parser for Ferro source files.

pub mod lexer;
pub mod symbol;
pub mod token;

pub use symbol::{Interner, Symbol};
```

- [ ] **Step 2: Run the tests and confirm they fail**

Run: `cargo test -p ferro_syntax`
Expected: FAIL (compile errors: `lex`, `Interner` and `TokenKind` are not defined yet).

- [ ] **Step 3: Write the implementation**

`crates/ferro_syntax/src/symbol.rs` (everything above the test module):

```rust
use std::collections::HashMap;

/// An interned identifier. Compare symbols instead of strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol(pub u32);

#[derive(Debug, Default)]
pub struct Interner {
    map: HashMap<String, Symbol>,
    strings: Vec<String>,
}

impl Interner {
    pub fn new() -> Interner {
        Interner::default()
    }

    pub fn intern(&mut self, s: &str) -> Symbol {
        if let Some(&sym) = self.map.get(s) {
            return sym;
        }
        let sym = Symbol(self.strings.len() as u32);
        self.strings.push(s.to_string());
        self.map.insert(s.to_string(), sym);
        sym
    }

    pub fn get(&self, sym: Symbol) -> &str {
        &self.strings[sym.0 as usize]
    }
}
```

`crates/ferro_syntax/src/token.rs`:

```rust
use ferro_diag::Span;

use crate::Symbol;

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Ident(Symbol),
    Int(u64),
    Float(f64),
    Char(char),
    Str(String),

    // Keywords
    Fn,
    Let,
    Var,
    Type,
    Struct,
    Enum,
    Impl,
    Match,
    If,
    Else,
    For,
    In,
    While,
    Loop,
    Break,
    Continue,
    Return,
    True,
    False,
    SelfValue,
    SelfType,

    // Punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Semi,
    Dot,
    DotDot,
    DotDotEq,
    Arrow,
    FatArrow,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Not,
    Amp,
    Pipe,
    Caret,
    Shl,
    Shr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,

    /// A statement-ending line break (see the newline rules in the lexer).
    Newline,
    Eof,
}

impl TokenKind {
    pub fn keyword(s: &str) -> Option<TokenKind> {
        use TokenKind::*;
        Some(match s {
            "fn" => Fn,
            "let" => Let,
            "var" => Var,
            "type" => Type,
            "struct" => Struct,
            "enum" => Enum,
            "impl" => Impl,
            "match" => Match,
            "if" => If,
            "else" => Else,
            "for" => For,
            "in" => In,
            "while" => While,
            "loop" => Loop,
            "break" => Break,
            "continue" => Continue,
            "return" => Return,
            "true" => True,
            "false" => False,
            "self" => SelfValue,
            "Self" => SelfType,
            _ => return None,
        })
    }

    /// True if a line break directly after this token does NOT end the statement.
    pub fn continues_line(&self) -> bool {
        use TokenKind::*;
        matches!(
            self,
            Plus | Minus
                | Star
                | Slash
                | Percent
                | Eq
                | EqEq
                | Ne
                | Lt
                | Le
                | Gt
                | Ge
                | AndAnd
                | OrOr
                | Amp
                | Pipe
                | Caret
                | Shl
                | Shr
                | PlusEq
                | MinusEq
                | StarEq
                | SlashEq
                | PercentEq
                | Arrow
                | FatArrow
                | Colon
                | Dot
                | Comma
                | LParen
                | LBracket
                | LBrace
        )
    }

    /// Short human-readable description for error messages.
    pub fn describe(&self) -> String {
        use TokenKind::*;
        let s = match self {
            Ident(_) => return "identifier".into(),
            Int(_) => return "integer literal".into(),
            Float(_) => return "float literal".into(),
            Char(_) => return "char literal".into(),
            Str(_) => return "string literal".into(),
            Newline => return "newline".into(),
            Eof => return "end of file".into(),
            Fn => "fn",
            Let => "let",
            Var => "var",
            Type => "type",
            Struct => "struct",
            Enum => "enum",
            Impl => "impl",
            Match => "match",
            If => "if",
            Else => "else",
            For => "for",
            In => "in",
            While => "while",
            Loop => "loop",
            Break => "break",
            Continue => "continue",
            Return => "return",
            True => "true",
            False => "false",
            SelfValue => "self",
            SelfType => "Self",
            LParen => "(",
            RParen => ")",
            LBrace => "{",
            RBrace => "}",
            LBracket => "[",
            RBracket => "]",
            Comma => ",",
            Colon => ":",
            Semi => ";",
            Dot => ".",
            DotDot => "..",
            DotDotEq => "..=",
            Arrow => "->",
            FatArrow => "=>",
            Question => "?",
            Plus => "+",
            Minus => "-",
            Star => "*",
            Slash => "/",
            Percent => "%",
            Eq => "=",
            EqEq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            AndAnd => "&&",
            OrOr => "||",
            Not => "!",
            Amp => "&",
            Pipe => "|",
            Caret => "^",
            Shl => "<<",
            Shr => ">>",
            PlusEq => "+=",
            MinusEq => "-=",
            StarEq => "*=",
            SlashEq => "/=",
            PercentEq => "%=",
        };
        format!("`{s}`")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}
```

`crates/ferro_syntax/src/lexer.rs` (everything above the test module):

```rust
//! Turns source text into tokens.
//!
//! Newline rules (spec §2.2): a line break produces a `Newline` token unless
//! the previous token continues the line (binary operator, `,`, `(`, `[`, `{`,
//! ...) or the next line starts with `.` (method chains). Runs of blank lines
//! and comment-only lines produce at most one `Newline`.

use ferro_diag::{Diagnostic, Diagnostics, Span};

use crate::Interner;
use crate::token::{Token, TokenKind};

pub fn lex(src: &str, interner: &mut Interner, diags: &mut Diagnostics) -> Vec<Token> {
    let mut lexer = Lexer {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: vec![],
        interner,
        diags,
    };
    lexer.run();
    lexer.tokens
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    interner: &'a mut Interner,
    diags: &'a mut Diagnostics,
}

impl Lexer<'_> {
    fn run(&mut self) {
        while let Some(c) = self.peek_char() {
            let start = self.pos;
            match c {
                ' ' | '\t' | '\r' => self.pos += 1,
                '\n' => {
                    self.pos += 1;
                    self.newline(start);
                }
                '/' if self.byte_at(self.pos + 1) == Some(b'/') => self.skip_comment(),
                'a'..='z' | 'A'..='Z' | '_' => self.ident(),
                '0'..='9' => self.number(),
                '"' => self.string(),
                '\'' => self.char_lit(),
                _ => {
                    if let Some((kind, len)) = self.punct() {
                        self.pos += len;
                        self.push(kind, start);
                    } else {
                        self.pos += c.len_utf8();
                        self.error(
                            Diagnostic::error("E0001", format!("unexpected character `{c}`"))
                                .primary(self.span_from(start), ""),
                        );
                    }
                }
            }
        }
        let end = self.src.len() as u32;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(end, end),
        });
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn byte_at(&self, i: usize) -> Option<u8> {
        self.bytes.get(i).copied()
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(start as u32, self.pos as u32)
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        let span = self.span_from(start);
        self.tokens.push(Token { kind, span });
    }

    fn error(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    fn newline(&mut self, start: usize) {
        let Some(last) = self.tokens.last() else {
            return;
        };
        if last.kind == TokenKind::Newline || last.kind.continues_line() {
            return;
        }
        if self.next_line_starts_with_dot() {
            return;
        }
        self.tokens.push(Token {
            kind: TokenKind::Newline,
            span: Span::new(start as u32, start as u32 + 1),
        });
    }

    /// Looks past whitespace, blank lines and comments for a leading `.` (but not `..`).
    fn next_line_starts_with_dot(&self) -> bool {
        let mut i = self.pos;
        loop {
            match self.byte_at(i) {
                Some(b' ' | b'\t' | b'\r' | b'\n') => i += 1,
                Some(b'/') if self.byte_at(i + 1) == Some(b'/') => {
                    while !matches!(self.byte_at(i), None | Some(b'\n')) {
                        i += 1;
                    }
                }
                Some(b'.') => return self.byte_at(i + 1) != Some(b'.'),
                _ => return false,
            }
        }
    }

    fn skip_comment(&mut self) {
        while !matches!(self.byte_at(self.pos), None | Some(b'\n')) {
            self.pos += 1;
        }
    }

    fn ident(&mut self) {
        let start = self.pos;
        while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            self.pos += 1;
        }
        let text = &self.src[start..self.pos];
        let kind = TokenKind::keyword(text)
            .unwrap_or_else(|| TokenKind::Ident(self.interner.intern(text)));
        self.push(kind, start);
    }

    fn number(&mut self) {
        let start = self.pos;
        let radix = match (self.byte_at(self.pos), self.byte_at(self.pos + 1)) {
            (Some(b'0'), Some(b'x')) => 16,
            (Some(b'0'), Some(b'b')) => 2,
            (Some(b'0'), Some(b'o')) => 8,
            _ => 10,
        };
        if radix != 10 {
            self.pos += 2;
        }
        let digits_start = self.pos;
        while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            // Stop before an exponent sign is handled below for floats.
            self.pos += 1;
        }
        let mut is_float = false;
        if radix == 10
            && self.byte_at(self.pos) == Some(b'.')
            && matches!(self.byte_at(self.pos + 1), Some(b) if b.is_ascii_digit())
        {
            is_float = true;
            self.pos += 1;
            while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_alphanumeric() || b == b'_')
            {
                self.pos += 1;
            }
        }
        if radix == 10
            && matches!(self.byte_at(self.pos.wrapping_sub(1)), Some(b'e' | b'E'))
            && matches!(self.byte_at(self.pos), Some(b'+' | b'-'))
        {
            is_float = true;
            self.pos += 1;
            while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_digit() || b == b'_') {
                self.pos += 1;
            }
        }
        let text: String = self.src[digits_start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        let is_exp_float = radix == 10 && text.contains(['e', 'E']);
        if is_float || is_exp_float {
            match text.parse::<f64>() {
                Ok(v) => self.push(TokenKind::Float(v), start),
                Err(_) => self.bad_number(start),
            }
        } else {
            match u64::from_str_radix(&text, radix) {
                Ok(v) => self.push(TokenKind::Int(v), start),
                Err(e) if *e.kind() == std::num::IntErrorKind::PosOverflow => {
                    self.error(
                        Diagnostic::error("E0003", "integer literal is too large")
                            .primary(self.span_from(start), "does not fit in 64 bits"),
                    );
                    self.push(TokenKind::Int(0), start);
                }
                Err(_) => self.bad_number(start),
            }
        }
    }

    fn bad_number(&mut self, start: usize) {
        self.error(
            Diagnostic::error("E0006", "invalid number literal").primary(self.span_from(start), ""),
        );
        self.push(TokenKind::Int(0), start);
    }

    /// Reads one (possibly escaped) character inside a string or char literal.
    /// Returns `None` at end of input.
    fn literal_char(&mut self) -> Option<char> {
        let c = self.peek_char()?;
        let start = self.pos;
        self.pos += c.len_utf8();
        if c != '\\' {
            return Some(c);
        }
        let e = self.peek_char()?;
        self.pos += e.len_utf8();
        let value = match e {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            '\\' => '\\',
            '"' => '"',
            '\'' => '\'',
            'u' => return Some(self.unicode_escape(start)),
            _ => {
                self.error(
                    Diagnostic::error("E0004", format!("unknown escape sequence `\\{e}`"))
                        .primary(self.span_from(start), ""),
                );
                e
            }
        };
        Some(value)
    }

    fn unicode_escape(&mut self, start: usize) -> char {
        let bad = |l: &mut Self| {
            l.error(
                Diagnostic::error("E0004", "invalid unicode escape")
                    .primary(l.span_from(start), "expected `\\u{XXXX}`"),
            );
            '\u{FFFD}'
        };
        if self.byte_at(self.pos) != Some(b'{') {
            return bad(self);
        }
        self.pos += 1;
        let hex_start = self.pos;
        while matches!(self.byte_at(self.pos), Some(b) if b.is_ascii_hexdigit()) {
            self.pos += 1;
        }
        let hex = &self.src[hex_start..self.pos];
        if self.byte_at(self.pos) != Some(b'}') {
            return bad(self);
        }
        self.pos += 1;
        match u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
            Some(c) => c,
            None => bad(self),
        }
    }

    fn string(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening quote
        let mut value = String::new();
        loop {
            if self.byte_at(self.pos) == Some(b'"') {
                self.pos += 1;
                break;
            }
            match self.literal_char() {
                Some(c) => value.push(c),
                None => {
                    self.error(
                        Diagnostic::error("E0002", "unterminated string literal").primary(
                            Span::new(start as u32, start as u32 + 1),
                            "string starts here",
                        ),
                    );
                    break;
                }
            }
        }
        self.push(TokenKind::Str(value), start);
    }

    fn char_lit(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening quote
        let c = if self.byte_at(self.pos) == Some(b'\'') {
            None
        } else {
            self.literal_char()
        };
        if c.is_none() || self.byte_at(self.pos) != Some(b'\'') {
            while !matches!(self.byte_at(self.pos), None | Some(b'\'' | b'\n')) {
                self.pos += 1;
            }
            if self.byte_at(self.pos) == Some(b'\'') {
                self.pos += 1;
            }
            self.error(
                Diagnostic::error("E0005", "char literal must contain exactly one character")
                    .primary(self.span_from(start), ""),
            );
            self.push(TokenKind::Char('\u{FFFD}'), start);
            return;
        }
        self.pos += 1; // closing quote
        self.push(TokenKind::Char(c.unwrap()), start);
    }

    fn punct(&self) -> Option<(TokenKind, usize)> {
        use TokenKind::*;
        let b = |i: usize| self.byte_at(self.pos + i).unwrap_or(0);
        let three = [b(0), b(1), b(2)];
        if &three == b"..=" {
            return Some((DotDotEq, 3));
        }
        let two = match [b(0), b(1)] {
            [b'.', b'.'] => Some(DotDot),
            [b'-', b'>'] => Some(Arrow),
            [b'=', b'>'] => Some(FatArrow),
            [b'=', b'='] => Some(EqEq),
            [b'!', b'='] => Some(Ne),
            [b'<', b'='] => Some(Le),
            [b'>', b'='] => Some(Ge),
            [b'&', b'&'] => Some(AndAnd),
            [b'|', b'|'] => Some(OrOr),
            [b'<', b'<'] => Some(Shl),
            [b'>', b'>'] => Some(Shr),
            [b'+', b'='] => Some(PlusEq),
            [b'-', b'='] => Some(MinusEq),
            [b'*', b'='] => Some(StarEq),
            [b'/', b'='] => Some(SlashEq),
            [b'%', b'='] => Some(PercentEq),
            _ => None,
        };
        if let Some(k) = two {
            return Some((k, 2));
        }
        let one = match b(0) {
            b'(' => LParen,
            b')' => RParen,
            b'{' => LBrace,
            b'}' => RBrace,
            b'[' => LBracket,
            b']' => RBracket,
            b',' => Comma,
            b':' => Colon,
            b';' => Semi,
            b'.' => Dot,
            b'?' => Question,
            b'+' => Plus,
            b'-' => Minus,
            b'*' => Star,
            b'/' => Slash,
            b'%' => Percent,
            b'=' => Eq,
            b'<' => Lt,
            b'>' => Gt,
            b'!' => Not,
            b'&' => Amp,
            b'|' => Pipe,
            b'^' => Caret,
            _ => return None,
        };
        Some((one, 1))
    }
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p ferro_syntax && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: `test result: ok. 5 passed`, with no clippy warnings and no formatting changes.

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock crates/ferro_syntax
git commit -m "feat(syntax): lexer with interning and newline-as-terminator rules"
```

---

### Task 3: AST and parser

Recursive-descent parser with Pratt-style binary expressions and error recovery at statement and item boundaries. Unsupported items (`type`, `impl`, ...) report E0199.

**Files:**
- Modify: `crates/ferro_syntax/src/lib.rs`
- Create: `crates/ferro_syntax/src/ast.rs`
- Create: `crates/ferro_syntax/src/dump.rs`
- Create: `crates/ferro_syntax/src/parser.rs`

**Interfaces:**
- Consumes: Task 2: `lex`, `Token`, `TokenKind`, `Interner`, `Symbol`. Task 1: `Diagnostic`, `Diagnostics`, `SourceFile`, `Span`.
- Produces:
  - `ast::{Module, Item, FnDecl, Param, TypeExpr, TypeExprKind, Block, Stmt, Expr, ExprKind, ExprId, Ident, BinOp, UnOp}`. `Module { items, exprs }` has `expr(ExprId) -> &Expr` and `alloc(kind, span) -> ExprId`.
  - `Item::Fn(FnDecl { name: Ident, params: Vec<Param>, ret: Option<TypeExpr>, body: Block, span })`
  - `Block { stmts, tail: Option<ExprId>, span }` and `Stmt::{Let { name, mutable, ty, init, span }, Expr(ExprId)}`
  - `ExprKind::{Int(u64), Float, Bool, Char, Str(String), Unit, Name(Symbol), Unary, Binary, Assign(Option<BinOp>, lhs, rhs), Call(callee, args), If(cond, Block, Option<ExprId>), While, Loop, Block, Break(Option), Continue, Return(Option), Error}`
  - `BinOp::as_str()` and `UnOp::as_str()`
  - `parse(&SourceFile, &mut Interner, &mut Diagnostics) -> Module`. Errors reported: E0101 (expected X, found Y), E0102 (expected expression), E0199 (unsupported item).
  - `dump::dump_module(&Module, &Interner) -> String` and `dump::dump_expr(...)`

- [ ] **Step 1: Write the failing tests**

Create each file below containing **only** its test module for now. The implementation goes above it in a later step.

`crates/ferro_syntax/src/parser.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dump::dump_module;

    /// Parses `src`, returning the S-expression dump and the error codes.
    fn parse_str(src: &str) -> (String, Vec<&'static str>) {
        let file = SourceFile::new("test.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let module = parse(&file, &mut interner, &mut diags);
        (
            dump_module(&module, &interner),
            diags.iter().map(|d| d.code).collect(),
        )
    }

    fn ok(src: &str) -> String {
        let (dump, codes) = parse_str(src);
        assert!(codes.is_empty(), "unexpected errors {codes:?} in:\n{src}");
        dump
    }

    /// Parses `body` as the body of `fn f()` and returns the block dump.
    fn body(body: &str) -> String {
        let dump = ok(&format!("fn f() {{\n{body}\n}}"));
        dump.strip_prefix("(fn f () ")
            .unwrap()
            .strip_suffix(')')
            .unwrap()
            .to_string()
    }

    #[test]
    fn precedence_and_associativity() {
        assert_eq!(body("1 + 2 * 3"), "(block => (+ 1 (* 2 3)))");
        assert_eq!(body("1 - 2 - 3"), "(block => (- (- 1 2) 3))");
        assert_eq!(
            body("a || b && c == d"),
            "(block => (|| a (&& b (== c d))))"
        );
        assert_eq!(body("-a * !b"), "(block => (* (- a) (! b)))");
        assert_eq!(
            body("1 | 2 ^ 3 & 4 << 5"),
            "(block => (| 1 (^ 2 (& 3 (<< 4 5)))))"
        );
        assert_eq!(body("(1 + 2) * 3"), "(block => (* (+ 1 2) 3))");
    }

    #[test]
    fn assignment_and_calls() {
        assert_eq!(body("x = y = 1"), "(block => (= x (= y 1)))");
        assert_eq!(
            body("x += f(1, g(2))"),
            "(block => (+= x (call f 1 (call g 2))))"
        );
        assert_eq!(body("f(\n  1,\n  2,\n)"), "(block => (call f 1 2))");
        assert_eq!(body("f()"), "(block => (call f))");
    }

    #[test]
    fn statements_and_tails() {
        assert_eq!(
            body("let x = 1\nvar y: int = 2\nx + y"),
            "(block (let x 1) (var y: int 2) => (+ x y))"
        );
        assert_eq!(body("f(); g();"), "(block (call f); (call g);)");
        assert_eq!(body("f()\ng()"), "(block (call f); => (call g))");
        assert_eq!(body("return\n"), "(block => (return))");
        assert_eq!(body("()"), "(block => ())");
    }

    #[test]
    fn control_flow() {
        assert_eq!(
            body("if a { 1 } else if b { 2 } else { 3 }"),
            "(block => (if a (block => 1) (if b (block => 2) (block => 3))))"
        );
        assert_eq!(
            body("if a {\n  f()\n}\nelse {\n  g()\n}"),
            "(block => (if a (block => (call f)) (block => (call g))))"
        );
        assert_eq!(
            body("while i < 10 { i += 1 }"),
            "(block => (while (< i 10) (block => (+= i 1))))"
        );
        assert_eq!(
            body("loop { break 5 }"),
            "(block => (loop (block => (break 5))))"
        );
        assert_eq!(
            body("loop { continue }"),
            "(block => (loop (block => (continue))))"
        );
    }

    #[test]
    fn functions() {
        assert_eq!(
            ok("fn add(a: int, b: int) -> int {\n  a + b\n}\n\nfn main() {}"),
            "(fn add (a: int b: int) -> int (block => (+ a b)))\n(fn main () (block))"
        );
        assert_eq!(
            ok("fn f(\n  a: int,\n) -> () { }"),
            "(fn f (a: int) -> () (block))"
        );
    }

    #[test]
    fn errors_recover() {
        // A bad statement is reported and parsing continues with the next one.
        let (dump, codes) = parse_str("fn f() {\n  let = 1\n  1 +\n}\nfn g() { 2 }");
        assert_eq!(codes, vec!["E0101", "E0102"]);
        assert!(dump.ends_with("(fn g () (block => 2))"), "{dump}");
        // Unsupported items are skipped.
        let (dump, codes) = parse_str("type P struct {}\nfn main() {}");
        assert_eq!(codes, vec!["E0199"]);
        assert_eq!(dump, "(fn main () (block))");
        // Junk at top level.
        assert_eq!(parse_str("42\nfn main() {}").1, vec!["E0101"]);
        // Two expressions on one line.
        assert_eq!(parse_str("fn f() { a b }").1, vec!["E0101"]);
    }
}
```

Then create the manifests and module roots, so the crate is wired up and the tests can be compiled:

`crates/ferro_syntax/src/lib.rs`:

```rust
//! Lexer, AST and parser for Ferro source files.

pub mod ast;
pub mod dump;
pub mod lexer;
pub mod parser;
pub mod symbol;
pub mod token;

pub use parser::parse;
pub use symbol::{Interner, Symbol};
```

- [ ] **Step 2: Run the tests and confirm they fail**

Run: `cargo test -p ferro_syntax`
Expected: FAIL (compile errors: the `ast`, `dump` and `parser` modules are empty).

- [ ] **Step 3: Write the implementation**

`crates/ferro_syntax/src/ast.rs`:

```rust
//! The abstract syntax tree. Expressions live in an arena inside `Module`
//! and are referred to by `ExprId`, so later stages can attach information
//! (types, resolutions) in side tables indexed by `ExprId`.

use ferro_diag::Span;

use crate::Symbol;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExprId(pub u32);

#[derive(Debug, Default)]
pub struct Module {
    pub items: Vec<Item>,
    pub exprs: Vec<Expr>,
}

impl Module {
    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id.0 as usize]
    }

    pub fn alloc(&mut self, kind: ExprKind, span: Span) -> ExprId {
        let id = ExprId(self.exprs.len() as u32);
        self.exprs.push(Expr { kind, span });
        id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ident {
    pub sym: Symbol,
    pub span: Span,
}

#[derive(Debug)]
pub enum Item {
    Fn(FnDecl),
}

#[derive(Debug)]
pub struct FnDecl {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug)]
pub struct Param {
    pub name: Ident,
    pub ty: TypeExpr,
}

#[derive(Clone, Debug)]
pub struct TypeExpr {
    pub kind: TypeExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TypeExprKind {
    Named(Symbol),
    Unit,
}

#[derive(Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// The final expression without a trailing `;`; it is the block's value.
    pub tail: Option<ExprId>,
    pub span: Span,
}

#[derive(Debug)]
pub enum Stmt {
    Let {
        name: Ident,
        mutable: bool,
        ty: Option<TypeExpr>,
        init: ExprId,
        span: Span,
    },
    Expr(ExprId),
}

#[derive(Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind {
    Int(u64),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(String),
    Unit,
    Name(Symbol),
    Unary(UnOp, ExprId),
    Binary(BinOp, ExprId, ExprId),
    /// `lhs = rhs` (op is `None`) or `lhs op= rhs`.
    Assign(Option<BinOp>, ExprId, ExprId),
    Call(ExprId, Vec<ExprId>),
    /// `if cond { then } else <else>` where `else` is a `Block` or `If` expr.
    If(ExprId, Block, Option<ExprId>),
    While(ExprId, Block),
    Loop(Block),
    Block(Block),
    Break(Option<ExprId>),
    Continue,
    Return(Option<ExprId>),
    /// Placeholder produced after a parse error.
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl BinOp {
    pub fn as_str(self) -> &'static str {
        use BinOp::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Rem => "%",
            And => "&&",
            Or => "||",
            BitAnd => "&",
            BitOr => "|",
            BitXor => "^",
            Shl => "<<",
            Shr => ">>",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnOp {
    Neg,
    Not,
}

impl UnOp {
    pub fn as_str(self) -> &'static str {
        match self {
            UnOp::Neg => "-",
            UnOp::Not => "!",
        }
    }
}
```

`crates/ferro_syntax/src/dump.rs`:

```rust
//! Compact S-expression printer for the AST, used by parser tests.

use crate::Interner;
use crate::ast::*;

pub fn dump_module(m: &Module, interner: &Interner) -> String {
    let d = Dumper { m, interner };
    m.items
        .iter()
        .map(|item| d.item(item))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn dump_expr(m: &Module, interner: &Interner, id: ExprId) -> String {
    Dumper { m, interner }.expr(id)
}

struct Dumper<'a> {
    m: &'a Module,
    interner: &'a Interner,
}

impl Dumper<'_> {
    fn name(&self, sym: crate::Symbol) -> &str {
        self.interner.get(sym)
    }

    fn item(&self, item: &Item) -> String {
        match item {
            Item::Fn(f) => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", self.name(p.name.sym), self.ty(&p.ty)))
                    .collect();
                let ret = f
                    .ret
                    .as_ref()
                    .map(|t| format!(" -> {}", self.ty(t)))
                    .unwrap_or_default();
                format!(
                    "(fn {} ({}){} {})",
                    self.name(f.name.sym),
                    params.join(" "),
                    ret,
                    self.block(&f.body)
                )
            }
        }
    }

    fn ty(&self, t: &TypeExpr) -> String {
        match &t.kind {
            TypeExprKind::Named(s) => self.name(*s).to_string(),
            TypeExprKind::Unit => "()".to_string(),
        }
    }

    fn block(&self, b: &Block) -> String {
        let mut parts: Vec<String> = b.stmts.iter().map(|s| self.stmt(s)).collect();
        if let Some(t) = b.tail {
            parts.push(format!("=> {}", self.expr(t)));
        }
        if parts.is_empty() {
            "(block)".to_string()
        } else {
            format!("(block {})", parts.join(" "))
        }
    }

    fn stmt(&self, s: &Stmt) -> String {
        match s {
            Stmt::Let {
                name,
                mutable,
                ty,
                init,
                ..
            } => {
                let kw = if *mutable { "var" } else { "let" };
                let ty = ty
                    .as_ref()
                    .map(|t| format!(": {}", self.ty(t)))
                    .unwrap_or_default();
                format!("({kw} {}{ty} {})", self.name(name.sym), self.expr(*init))
            }
            Stmt::Expr(e) => format!("{};", self.expr(*e)),
        }
    }

    fn expr(&self, id: ExprId) -> String {
        match &self.m.expr(id).kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(v) => format!("{v:?}"),
            ExprKind::Bool(v) => v.to_string(),
            ExprKind::Char(c) => format!("{c:?}"),
            ExprKind::Str(s) => format!("{s:?}"),
            ExprKind::Unit => "()".to_string(),
            ExprKind::Name(s) => self.name(*s).to_string(),
            ExprKind::Unary(op, a) => format!("({} {})", op.as_str(), self.expr(*a)),
            ExprKind::Binary(op, a, b) => {
                format!("({} {} {})", op.as_str(), self.expr(*a), self.expr(*b))
            }
            ExprKind::Assign(op, a, b) => {
                let op = op.map(|o| o.as_str()).unwrap_or("");
                format!("({op}= {} {})", self.expr(*a), self.expr(*b))
            }
            ExprKind::Call(f, args) => {
                let mut parts = vec!["call".to_string(), self.expr(*f)];
                parts.extend(args.iter().map(|a| self.expr(*a)));
                format!("({})", parts.join(" "))
            }
            ExprKind::If(c, then, els) => match els {
                Some(e) => format!(
                    "(if {} {} {})",
                    self.expr(*c),
                    self.block(then),
                    self.expr(*e)
                ),
                None => format!("(if {} {})", self.expr(*c), self.block(then)),
            },
            ExprKind::While(c, body) => format!("(while {} {})", self.expr(*c), self.block(body)),
            ExprKind::Loop(body) => format!("(loop {})", self.block(body)),
            ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) => match v {
                Some(v) => format!("(break {})", self.expr(*v)),
                None => "(break)".to_string(),
            },
            ExprKind::Continue => "(continue)".to_string(),
            ExprKind::Return(v) => match v {
                Some(v) => format!("(return {})", self.expr(*v)),
                None => "(return)".to_string(),
            },
            ExprKind::Error => "<error>".to_string(),
        }
    }
}
```

`crates/ferro_syntax/src/parser.rs` (everything above the test module):

```rust
//! Recursive-descent parser with Pratt-style binary expressions.
//!
//! Error handling: every `parse_*` function returns `Option`. `None` means an
//! error was already reported; the caller recovers by skipping to the next
//! statement (`recover_stmt`) or item (`recover_item`).

use ferro_diag::{Diagnostic, Diagnostics, SourceFile, Span};

use crate::Interner;
use crate::ast::*;
use crate::lexer::lex;
use crate::token::{Token, TokenKind};

/// Lex and parse a whole file.
pub fn parse(file: &SourceFile, interner: &mut Interner, diags: &mut Diagnostics) -> Module {
    let tokens = lex(&file.text, interner, diags);
    Parser {
        tokens,
        pos: 0,
        module: Module::default(),
        diags,
    }
    .parse_module()
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    module: Module,
    diags: &'a mut Diagnostics,
}

impl Parser<'_> {
    // ----- token helpers -------------------------------------------------

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    fn peek_span(&self) -> Span {
        self.tokens[self.pos].span
    }

    fn bump(&mut self) -> Token {
        let tok = self.tokens[self.pos].clone();
        if tok.kind != TokenKind::Eof {
            self.pos += 1;
        }
        tok
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.peek() == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn skip_newlines(&mut self) {
        while self.at(&TokenKind::Newline) {
            self.bump();
        }
    }

    fn error_expected(&mut self, what: &str) {
        let found = self.peek().describe();
        let span = self.peek_span();
        self.diags.push(
            Diagnostic::error("E0101", format!("expected {what}, found {found}")).primary(span, ""),
        );
    }

    fn expect(&mut self, kind: TokenKind) -> Option<Span> {
        if self.at(&kind) {
            Some(self.bump().span)
        } else {
            self.error_expected(&kind.describe());
            None
        }
    }

    fn expect_ident(&mut self, what: &str) -> Option<Ident> {
        if let TokenKind::Ident(sym) = *self.peek() {
            let span = self.bump().span;
            Some(Ident { sym, span })
        } else {
            self.error_expected(what);
            None
        }
    }

    fn alloc(&mut self, kind: ExprKind, span: Span) -> ExprId {
        self.module.alloc(kind, span)
    }

    fn span_of(&self, id: ExprId) -> Span {
        self.module.expr(id).span
    }

    // ----- recovery ------------------------------------------------------

    /// Skip to the end of the current statement: a newline or `;` at nesting
    /// depth 0 (consumed), or a `}` that closes the enclosing block (not consumed).
    fn recover_stmt(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                TokenKind::Eof => return,
                TokenKind::Newline | TokenKind::Semi if depth == 0 => {
                    self.bump();
                    return;
                }
                TokenKind::RBrace if depth == 0 => return,
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// Skip to the next `fn` keyword or end of file.
    fn recover_item(&mut self) {
        self.bump();
        while !matches!(self.peek(), TokenKind::Fn | TokenKind::Eof) {
            self.bump();
        }
    }

    // ----- items ---------------------------------------------------------

    fn parse_module(mut self) -> Module {
        loop {
            self.skip_newlines();
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::Fn => match self.parse_fn() {
                    Some(f) => self.module.items.push(Item::Fn(f)),
                    None => self.recover_item(),
                },
                TokenKind::Type | TokenKind::Impl | TokenKind::Struct | TokenKind::Enum => {
                    let what = self.peek().describe();
                    let span = self.peek_span();
                    self.diags.push(
                        Diagnostic::error(
                            "E0199",
                            format!("{what} declarations are not supported yet"),
                        )
                        .primary(span, "not supported in this version of ferro"),
                    );
                    self.recover_item();
                }
                _ => {
                    self.error_expected("an item (`fn`)");
                    self.recover_item();
                }
            }
        }
        self.module
    }

    fn parse_fn(&mut self) -> Option<FnDecl> {
        let start = self.expect(TokenKind::Fn)?;
        let name = self.expect_ident("a function name")?;
        self.expect(TokenKind::LParen)?;
        let mut params = vec![];
        loop {
            self.skip_newlines();
            if self.at(&TokenKind::RParen) {
                break;
            }
            let pname = self.expect_ident("a parameter name")?;
            self.expect(TokenKind::Colon)?;
            let ty = self.parse_type()?;
            params.push(Param { name: pname, ty });
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        let span = start.to(body.span);
        Some(FnDecl {
            name,
            params,
            ret,
            body,
            span,
        })
    }

    fn parse_type(&mut self) -> Option<TypeExpr> {
        match *self.peek() {
            TokenKind::Ident(sym) => {
                let span = self.bump().span;
                Some(TypeExpr {
                    kind: TypeExprKind::Named(sym),
                    span,
                })
            }
            TokenKind::LParen => {
                let start = self.bump().span;
                let end = self.expect(TokenKind::RParen)?;
                Some(TypeExpr {
                    kind: TypeExprKind::Unit,
                    span: start.to(end),
                })
            }
            _ => {
                self.error_expected("a type");
                None
            }
        }
    }

    // ----- blocks and statements -----------------------------------------

    fn parse_block(&mut self) -> Option<Block> {
        let start = self.expect(TokenKind::LBrace)?;
        let mut stmts = vec![];
        let mut tail = None;
        loop {
            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Semi) {}
            if matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            if matches!(self.peek(), TokenKind::Let | TokenKind::Var) {
                match self.parse_let() {
                    Some(stmt) => stmts.push(stmt),
                    None => self.recover_stmt(),
                }
                continue;
            }
            let Some(expr) = self.parse_expr() else {
                self.recover_stmt();
                continue;
            };
            match self.peek() {
                TokenKind::Semi => {
                    self.bump();
                    stmts.push(Stmt::Expr(expr));
                }
                TokenKind::RBrace => {
                    tail = Some(expr);
                    break;
                }
                TokenKind::Newline => {
                    self.skip_newlines();
                    if self.at(&TokenKind::RBrace) {
                        tail = Some(expr);
                        break;
                    }
                    stmts.push(Stmt::Expr(expr));
                }
                TokenKind::Eof => stmts.push(Stmt::Expr(expr)),
                _ => {
                    self.error_expected("a newline or `;` after the expression");
                    stmts.push(Stmt::Expr(expr));
                    self.recover_stmt();
                }
            }
        }
        let end = self.expect(TokenKind::RBrace)?;
        Some(Block {
            stmts,
            tail,
            span: start.to(end),
        })
    }

    fn parse_let(&mut self) -> Option<Stmt> {
        let kw = self.bump();
        let mutable = kw.kind == TokenKind::Var;
        let name = self.expect_ident("a variable name")?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq)?;
        let init = self.parse_expr()?;
        match self.peek() {
            TokenKind::Newline | TokenKind::Semi => {
                self.bump();
            }
            TokenKind::RBrace | TokenKind::Eof => {}
            _ => {
                self.error_expected("a newline or `;` after the `let` statement");
                return None;
            }
        }
        let span = kw.span.to(self.span_of(init));
        Some(Stmt::Let {
            name,
            mutable,
            ty,
            init,
            span,
        })
    }

    // ----- expressions ---------------------------------------------------

    fn parse_expr(&mut self) -> Option<ExprId> {
        let lhs = self.parse_binary(1)?;
        let op = match self.peek() {
            TokenKind::Eq => None,
            TokenKind::PlusEq => Some(BinOp::Add),
            TokenKind::MinusEq => Some(BinOp::Sub),
            TokenKind::StarEq => Some(BinOp::Mul),
            TokenKind::SlashEq => Some(BinOp::Div),
            TokenKind::PercentEq => Some(BinOp::Rem),
            _ => return Some(lhs),
        };
        self.bump();
        let rhs = self.parse_expr()?;
        let span = self.span_of(lhs).to(self.span_of(rhs));
        Some(self.alloc(ExprKind::Assign(op, lhs, rhs), span))
    }

    fn binop(kind: &TokenKind) -> Option<(BinOp, u8)> {
        use TokenKind as T;
        Some(match kind {
            T::OrOr => (BinOp::Or, 1),
            T::AndAnd => (BinOp::And, 2),
            T::EqEq => (BinOp::Eq, 3),
            T::Ne => (BinOp::Ne, 3),
            T::Lt => (BinOp::Lt, 3),
            T::Le => (BinOp::Le, 3),
            T::Gt => (BinOp::Gt, 3),
            T::Ge => (BinOp::Ge, 3),
            T::Pipe => (BinOp::BitOr, 4),
            T::Caret => (BinOp::BitXor, 5),
            T::Amp => (BinOp::BitAnd, 6),
            T::Shl => (BinOp::Shl, 7),
            T::Shr => (BinOp::Shr, 7),
            T::Plus => (BinOp::Add, 8),
            T::Minus => (BinOp::Sub, 8),
            T::Star => (BinOp::Mul, 9),
            T::Slash => (BinOp::Div, 9),
            T::Percent => (BinOp::Rem, 9),
            _ => return None,
        })
    }

    fn parse_binary(&mut self, min_prec: u8) -> Option<ExprId> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, prec)) = Self::binop(self.peek()) {
            if prec < min_prec {
                break;
            }
            self.bump();
            let rhs = self.parse_binary(prec + 1)?;
            let span = self.span_of(lhs).to(self.span_of(rhs));
            lhs = self.alloc(ExprKind::Binary(op, lhs, rhs), span);
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<ExprId> {
        let op = match self.peek() {
            TokenKind::Minus => UnOp::Neg,
            TokenKind::Not => UnOp::Not,
            _ => return self.parse_postfix(),
        };
        let start = self.bump().span;
        let operand = self.parse_unary()?;
        let span = start.to(self.span_of(operand));
        Some(self.alloc(ExprKind::Unary(op, operand), span))
    }

    fn parse_postfix(&mut self) -> Option<ExprId> {
        let mut expr = self.parse_primary()?;
        while self.at(&TokenKind::LParen) {
            self.bump();
            let mut args = vec![];
            loop {
                self.skip_newlines();
                if self.at(&TokenKind::RParen) {
                    break;
                }
                args.push(self.parse_expr()?);
                self.skip_newlines();
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.skip_newlines();
            let end = self.expect(TokenKind::RParen)?;
            let span = self.span_of(expr).to(end);
            expr = self.alloc(ExprKind::Call(expr, args), span);
        }
        Some(expr)
    }

    fn parse_primary(&mut self) -> Option<ExprId> {
        let span = self.peek_span();
        let kind = match self.peek().clone() {
            TokenKind::Int(v) => ExprKind::Int(v),
            TokenKind::Float(v) => ExprKind::Float(v),
            TokenKind::Char(c) => ExprKind::Char(c),
            TokenKind::Str(s) => ExprKind::Str(s),
            TokenKind::True => ExprKind::Bool(true),
            TokenKind::False => ExprKind::Bool(false),
            TokenKind::Ident(sym) => ExprKind::Name(sym),
            TokenKind::LParen => return self.parse_paren(),
            TokenKind::LBrace => {
                let block = self.parse_block()?;
                let span = block.span;
                return Some(self.alloc(ExprKind::Block(block), span));
            }
            TokenKind::If => return self.parse_if(),
            TokenKind::While => {
                self.bump();
                let cond = self.parse_expr()?;
                let body = self.parse_block()?;
                let span = span.to(body.span);
                return Some(self.alloc(ExprKind::While(cond, body), span));
            }
            TokenKind::Loop => {
                self.bump();
                let body = self.parse_block()?;
                let span = span.to(body.span);
                return Some(self.alloc(ExprKind::Loop(body), span));
            }
            TokenKind::Break => {
                self.bump();
                let value = self.parse_optional_value()?;
                let span = value.map(|v| span.to(self.span_of(v))).unwrap_or(span);
                return Some(self.alloc(ExprKind::Break(value), span));
            }
            TokenKind::Return => {
                self.bump();
                let value = self.parse_optional_value()?;
                let span = value.map(|v| span.to(self.span_of(v))).unwrap_or(span);
                return Some(self.alloc(ExprKind::Return(value), span));
            }
            TokenKind::Continue => ExprKind::Continue,
            _ => {
                let found = self.peek().describe();
                self.diags.push(
                    Diagnostic::error("E0102", format!("expected an expression, found {found}"))
                        .primary(span, ""),
                );
                return None;
            }
        };
        self.bump();
        Some(self.alloc(kind, span))
    }

    /// The optional operand of `break` / `return`. Returns `Some(None)` when
    /// there is no operand and `None` on a parse error.
    fn parse_optional_value(&mut self) -> Option<Option<ExprId>> {
        let ends = matches!(
            self.peek(),
            TokenKind::Newline
                | TokenKind::Semi
                | TokenKind::RBrace
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::Comma
                | TokenKind::Eof
        );
        if ends {
            Some(None)
        } else {
            self.parse_expr().map(Some)
        }
    }

    fn parse_paren(&mut self) -> Option<ExprId> {
        let start = self.bump().span; // (
        self.skip_newlines();
        if self.at(&TokenKind::RParen) {
            let end = self.bump().span;
            return Some(self.alloc(ExprKind::Unit, start.to(end)));
        }
        let inner = self.parse_expr()?;
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        Some(inner)
    }

    fn parse_if(&mut self) -> Option<ExprId> {
        let start = self.bump().span; // if
        let cond = self.parse_expr()?;
        let then = self.parse_block()?;
        let mut end = then.span;
        // Allow `else` on the line after the closing `}`.
        let save = self.pos;
        self.skip_newlines();
        let els = if self.eat(&TokenKind::Else) {
            let e = if self.at(&TokenKind::If) {
                self.parse_if()?
            } else {
                let block = self.parse_block()?;
                let span = block.span;
                self.alloc(ExprKind::Block(block), span)
            };
            end = self.span_of(e);
            Some(e)
        } else {
            self.pos = save;
            None
        };
        Some(self.alloc(ExprKind::If(cond, then, els), start.to(end)))
    }
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p ferro_syntax && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: `test result: ok. 11 passed`, with no clippy warnings and no formatting changes.

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock crates/ferro_syntax
git commit -m "feat(syntax): arena AST, Pratt parser with error recovery, S-expression dump"
```

---

### Task 4: Type checker (`ferro_sema`)

Resolves names, checks types with local inference inside each function body, validates `main`, and parses `println` format strings. The results go into `Tables` side tables.

**Files:**
- Create: `crates/ferro_sema/Cargo.toml`
- Create: `crates/ferro_sema/src/lib.rs`
- Create: `crates/ferro_sema/src/ty.rs`
- Create: `crates/ferro_sema/src/format.rs`
- Create: `crates/ferro_sema/src/tables.rs`
- Create: `crates/ferro_sema/src/check.rs`

**Interfaces:**
- Consumes: Task 3: `ast::*`, `parse`, `Interner`, `Symbol`. Task 1: `Diagnostic`, `Diagnostics`, `Span`, `SourceFile`.
- Produces:
  - `Ty::{Int, Bool, Unit, Never, Error}` and `Ty::name()`. `int` and `i64` both resolve to `Ty::Int`.
  - `FmtPiece::{Lit(String), Arg}` and `format::parse_format(&str) -> Result<Vec<FmtPiece>, String>`
  - `LocalId(u32)`, `FnId(u32)` (equal to the item index), `Builtin::{Print, Println, Eprintln, Panic}` and `Res::{Local, Fn, Builtin}`
  - `LocalInfo { name, ty, mutable, span }`, `FnSig { params, ret }` and `FnInfo { name, sig, params: Vec<LocalId>, item, span }`
  - `Tables { fns, locals, expr_ty, res, let_local, fmt, main_fn }`, with `ty(ExprId) -> Ty` and `local(LocalId) -> &LocalInfo`. `let_local` is keyed by the let's **initializer** `ExprId`, and `fmt` is keyed by the **call** `ExprId`.
  - `check(&Module, &Interner, &mut Diagnostics) -> Tables`. Errors reported: E0201–E0218 and E0299, as tested below.

- [ ] **Step 1: Write the failing tests**

Create each file below containing **only** its test module for now. The implementation goes above it in a later step.

`crates/ferro_sema/src/format.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use FmtPiece::*;

    #[test]
    fn parses_placeholders_and_escapes() {
        assert_eq!(
            parse_format("a {} b {:?}"),
            Ok(vec![Lit("a ".into()), Arg, Lit(" b ".into()), Arg])
        );
        assert_eq!(parse_format("{{}}"), Ok(vec![Lit("{}".into())]));
        assert_eq!(parse_format(""), Ok(vec![]));
        assert!(parse_format("{").is_err());
        assert!(parse_format("}").is_err());
        assert!(parse_format("{x}").is_err());
    }
}
```

`crates/ferro_sema/src/check.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use ferro_diag::SourceFile;
    use ferro_syntax::parse;

    use super::*;

    /// Type-checks `src` and returns the error codes reported (in order).
    fn codes(src: &str) -> Vec<&'static str> {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        assert!(!diags.has_errors(), "parse errors in test source");
        check(&m, &interner, &mut diags);
        diags.iter().map(|d| d.code).collect()
    }

    fn ok(src: &str) {
        assert_eq!(codes(src), Vec::<&str>::new(), "in:\n{src}");
    }

    #[test]
    fn well_typed_programs() {
        ok("fn main() {}");
        ok(
            "fn add(a: int, b: i64) -> int { a + b }\nfn main() { let x = add(1, 2)\n println(\"{}\", x) }",
        );
        ok("fn f(b: bool) -> int { if b { 1 } else { 2 } }\nfn main() {}");
        ok("fn f() -> int { return 1 }\nfn main() {}");
        ok("fn f() -> int { loop { break 3 } }\nfn main() {}");
        ok("fn f() -> int { panic(\"no\") }\nfn main() {}");
        ok("fn main() { var i = 0\n while i < 3 { i += 1 } }");
        ok(
            "fn main() { let x = 1\n { let x = true\n println(\"{}\", x) }\n println(\"{}\", x + 1) }",
        );
        ok("fn main() { println(\"{{}} {} {:?}\", 1 == 2, !5) }");
        ok("fn f(x: int) -> int { if x < 0 { return 0 }\n x }\nfn main() {}");
    }

    #[test]
    fn name_errors() {
        assert_eq!(codes("fn main() { x }"), ["E0201"]);
        assert_eq!(codes("fn main() { foo() }"), ["E0201"]);
        assert_eq!(codes("fn f(x: Foo) {}\nfn main() {}"), ["E0204"]);
        assert_eq!(codes("fn f() {}\nfn main() { let g = f }"), ["E0207"]);
        assert_eq!(codes("fn main() { let x = 1\n x() }"), ["E0214"]);
    }

    #[test]
    fn type_errors() {
        assert_eq!(codes("fn main() { let x: int = true }"), ["E0202"]);
        assert_eq!(codes("fn main() { if 1 {} }"), ["E0202"]);
        assert_eq!(codes("fn f() -> int { true }\nfn main() {}"), ["E0202"]);
        assert_eq!(codes("fn f() -> int {}\nfn main() {}"), ["E0202"]);
        assert_eq!(
            codes("fn main() { let x = if true { 1 } else { false } }"),
            ["E0202"]
        );
        assert_eq!(codes("fn main() { let _x = 1 + true }"), ["E0202"]);
        assert_eq!(codes("fn main() { let _x = 1 == true }"), ["E0202"]);
        assert_eq!(codes("fn f(a: int) {}\nfn main() { f(1, 2) }"), ["E0203"]);
        assert_eq!(codes("fn f(a: int) {}\nfn main() { f(true) }"), ["E0202"]);
    }

    #[test]
    fn mutability_and_control_flow_errors() {
        assert_eq!(codes("fn main() { let x = 1\n x = 2 }"), ["E0208"]);
        assert_eq!(codes("fn main() { 1 = 2 }"), ["E0213"]);
        assert_eq!(codes("fn main() { break }"), ["E0209"]);
        assert_eq!(codes("fn main() { continue }"), ["E0209"]);
        assert_eq!(codes("fn main() { while true { break 1 } }"), ["E0210"]);
        assert_eq!(
            codes("fn f() -> int { loop { break true } }\nfn main() {}"),
            ["E0202"]
        );
    }

    #[test]
    fn item_errors() {
        assert_eq!(codes("fn f() {}"), ["E0211"]);
        assert_eq!(codes("fn main(x: int) {}"), ["E0211"]);
        assert_eq!(codes("fn main() {}\nfn main() {}"), ["E0212"]);
    }

    #[test]
    fn builtin_errors() {
        assert_eq!(codes("fn main() { println(1) }"), ["E0215"]);
        assert_eq!(codes("fn main() { println(\"{}\") }"), ["E0217"]);
        assert_eq!(codes("fn main() { println(\"{\") }"), ["E0216"]);
        assert_eq!(codes("fn main() { println(\"{}\", ()) }"), ["E0218"]);
        assert_eq!(codes("fn main() { let s = \"hi\" }"), ["E0299"]);
        assert_eq!(codes("fn main() { let f = 1.5 }"), ["E0299"]);
    }
}
```

Then create the manifests and module roots, so the crate is wired up and the tests can be compiled:

`crates/ferro_sema/Cargo.toml`:

```toml
[package]
name = "ferro_sema"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
ferro_diag.workspace = true
ferro_syntax.workspace = true
```

`crates/ferro_sema/src/lib.rs`:

```rust
//! Name resolution and type checking. Produces `Tables`: side tables keyed
//! by `ExprId` that later stages read alongside the AST.

mod check;
pub mod format;
mod tables;
mod ty;

pub use check::check;
pub use format::FmtPiece;
pub use tables::{Builtin, FnId, FnInfo, FnSig, LocalId, LocalInfo, Res, Tables};
pub use ty::Ty;
```

- [ ] **Step 2: Run the tests and confirm they fail**

Run: `cargo test -p ferro_sema`
Expected: FAIL (compile errors: `check`, `Tables` and `Ty` are not defined yet).

- [ ] **Step 3: Write the implementation**

`crates/ferro_sema/src/ty.rs`:

```rust
/// Semantic types. `Never` is the type of `return`, `break`, `continue` and
/// `panic(...)`; it coerces to every type. `Error` marks an expression whose
/// type could not be determined (an error was already reported).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Int,
    Bool,
    Unit,
    Never,
    Error,
}

impl Ty {
    pub fn name(self) -> &'static str {
        match self {
            Ty::Int => "i64",
            Ty::Bool => "bool",
            Ty::Unit => "()",
            Ty::Never => "!",
            Ty::Error => "{error}",
        }
    }
}
```

`crates/ferro_sema/src/format.rs` (everything above the test module):

```rust
//! Parsing of `println` format strings: `{}` and `{:?}` are placeholders,
//! `{{` and `}}` are literal braces.

#[derive(Clone, Debug, PartialEq)]
pub enum FmtPiece {
    Lit(String),
    Arg,
}

pub fn parse_format(s: &str) -> Result<Vec<FmtPiece>, String> {
    let mut pieces = vec![];
    let mut lit = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                lit.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                lit.push('}');
            }
            '{' => {
                let mut spec = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => spec.push(c),
                        None => return Err("unclosed `{` in format string".into()),
                    }
                }
                if !spec.is_empty() && spec != ":?" {
                    return Err(format!(
                        "unsupported format spec `{{{spec}}}`; use `{{}}` or `{{:?}}`"
                    ));
                }
                if !lit.is_empty() {
                    pieces.push(FmtPiece::Lit(std::mem::take(&mut lit)));
                }
                pieces.push(FmtPiece::Arg);
            }
            '}' => {
                return Err("unmatched `}` in format string; use `}}` for a literal brace".into());
            }
            c => lit.push(c),
        }
    }
    if !lit.is_empty() {
        pieces.push(FmtPiece::Lit(lit));
    }
    Ok(pieces)
}
```

`crates/ferro_sema/src/tables.rs`:

```rust
use std::collections::HashMap;

use ferro_diag::Span;
use ferro_syntax::Symbol;
use ferro_syntax::ast::ExprId;

use crate::{FmtPiece, Ty};

/// Index into `Tables::locals`. Unique across the whole module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

/// Index into `Tables::fns`; equal to the function's position among the
/// module's `fn` items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FnId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Println,
    Eprintln,
    Panic,
}

/// What a `Name` expression refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Res {
    Local(LocalId),
    Fn(FnId),
    Builtin(Builtin),
}

#[derive(Clone, Debug)]
pub struct LocalInfo {
    pub name: Symbol,
    pub ty: Ty,
    pub mutable: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub params: Vec<Ty>,
    pub ret: Ty,
}

#[derive(Clone, Debug)]
pub struct FnInfo {
    pub name: Symbol,
    pub sig: FnSig,
    /// One local per parameter, in order.
    pub params: Vec<LocalId>,
    /// Index into `Module::items`.
    pub item: usize,
    pub span: Span,
}

#[derive(Debug, Default)]
pub struct Tables {
    pub fns: Vec<FnInfo>,
    pub locals: Vec<LocalInfo>,
    /// Type of every expression, indexed by `ExprId`.
    pub expr_ty: Vec<Ty>,
    /// Resolution of every `Name` expression.
    pub res: HashMap<ExprId, Res>,
    /// The local introduced by each `let`/`var`, keyed by its initializer.
    pub let_local: HashMap<ExprId, LocalId>,
    /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
    pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
    pub main_fn: Option<FnId>,
}

impl Tables {
    pub fn ty(&self, e: ExprId) -> Ty {
        self.expr_ty[e.0 as usize]
    }

    pub fn local(&self, id: LocalId) -> &LocalInfo {
        &self.locals[id.0 as usize]
    }
}
```

`crates/ferro_sema/src/check.rs` (everything above the test module):

```rust
use std::collections::HashMap;

use ferro_diag::{Diagnostic, Diagnostics, Span};
use ferro_syntax::ast::*;
use ferro_syntax::{Interner, Symbol};

use crate::format::parse_format;
use crate::{Builtin, FmtPiece, FnId, FnInfo, FnSig, LocalId, LocalInfo, Res, Tables, Ty};

pub fn check(module: &Module, interner: &Interner, diags: &mut Diagnostics) -> Tables {
    let mut cx = Checker {
        m: module,
        interner,
        diags,
        t: Tables {
            expr_ty: vec![Ty::Error; module.exprs.len()],
            ..Tables::default()
        },
        fn_by_name: HashMap::new(),
        scopes: vec![],
        ret_ty: Ty::Unit,
        loops: vec![],
    };
    cx.collect_fns();
    cx.check_main();
    for (i, item) in module.items.iter().enumerate() {
        let Item::Fn(f) = item;
        cx.check_fn(FnId(i as u32), f);
    }
    cx.t
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopKind {
    While,
    Loop,
}

struct LoopCx {
    kind: LoopKind,
    break_ty: Option<Ty>,
}

struct Checker<'a> {
    m: &'a Module,
    interner: &'a Interner,
    diags: &'a mut Diagnostics,
    t: Tables,
    fn_by_name: HashMap<Symbol, FnId>,
    scopes: Vec<HashMap<Symbol, LocalId>>,
    ret_ty: Ty,
    loops: Vec<LoopCx>,
}

impl Checker<'_> {
    fn name(&self, sym: Symbol) -> &str {
        self.interner.get(sym)
    }

    fn err(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    fn span(&self, e: ExprId) -> Span {
        self.m.expr(e).span
    }

    // ----- items ---------------------------------------------------------

    fn resolve_type(&mut self, t: &TypeExpr) -> Ty {
        match t.kind {
            TypeExprKind::Unit => Ty::Unit,
            TypeExprKind::Named(sym) => match self.name(sym) {
                "int" | "i64" => Ty::Int,
                "bool" => Ty::Bool,
                other => {
                    let msg = format!("cannot find type `{other}` in this scope");
                    self.err(Diagnostic::error("E0204", msg).primary(t.span, "not found"));
                    Ty::Error
                }
            },
        }
    }

    fn new_local(&mut self, name: Ident, ty: Ty, mutable: bool) -> LocalId {
        let id = LocalId(self.t.locals.len() as u32);
        self.t.locals.push(LocalInfo {
            name: name.sym,
            ty,
            mutable,
            span: name.span,
        });
        id
    }

    fn collect_fns(&mut self) {
        for (i, item) in self.m.items.iter().enumerate() {
            let Item::Fn(f) = item;
            let params: Vec<Ty> = f.params.iter().map(|p| self.resolve_type(&p.ty)).collect();
            let ret = f
                .ret
                .as_ref()
                .map(|t| self.resolve_type(t))
                .unwrap_or(Ty::Unit);
            let param_locals = f
                .params
                .iter()
                .zip(&params)
                .map(|(p, &ty)| self.new_local(p.name, ty, false))
                .collect();
            let id = FnId(i as u32);
            if let Some(&prev) = self.fn_by_name.get(&f.name.sym) {
                let prev_span = self.t.fns[prev.0 as usize].span;
                let msg = format!(
                    "the function `{}` is defined multiple times",
                    self.name(f.name.sym)
                );
                self.err(
                    Diagnostic::error("E0212", msg)
                        .primary(f.name.span, "redefined here")
                        .secondary(prev_span, "first defined here"),
                );
            } else {
                self.fn_by_name.insert(f.name.sym, id);
            }
            self.t.fns.push(FnInfo {
                name: f.name.sym,
                sig: FnSig { params, ret },
                params: param_locals,
                item: i,
                span: f.name.span,
            });
        }
    }

    fn check_main(&mut self) {
        let main = self
            .fn_by_name
            .iter()
            .find(|(s, _)| self.interner.get(**s) == "main")
            .map(|(_, &id)| id);
        let Some(id) = main else {
            self.err(
                Diagnostic::error("E0211", "no `main` function found")
                    .hint("add `fn main() { ... }`"),
            );
            return;
        };
        let info = &self.t.fns[id.0 as usize];
        if !info.sig.params.is_empty() || !matches!(info.sig.ret, Ty::Unit | Ty::Error) {
            let span = info.span;
            self.err(
                Diagnostic::error("E0211", "`main` must take no parameters and return `()`")
                    .primary(span, "invalid `main` signature"),
            );
        }
        self.t.main_fn = Some(id);
    }

    fn check_fn(&mut self, id: FnId, f: &FnDecl) {
        let info = self.t.fns[id.0 as usize].clone();
        self.ret_ty = info.sig.ret;
        let mut scope = HashMap::new();
        for local in &info.params {
            scope.insert(self.t.local(*local).name, *local);
        }
        self.scopes = vec![scope];
        let body_ty = self.block(&f.body);
        let span = f.body.tail.map(|t| self.span(t)).unwrap_or(f.body.span);
        self.coerce(body_ty, info.sig.ret, span);
    }

    // ----- helpers -------------------------------------------------------

    /// Checks that a value of type `found` can be used where `expected` is
    /// required, reporting E0202 if not. `Never` and `Error` fit anywhere.
    fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
        if found == expected || matches!(found, Ty::Never | Ty::Error) || expected == Ty::Error {
            return true;
        }
        self.err(Diagnostic::error("E0202", "mismatched types").primary(
            span,
            format!("expected `{}`, found `{}`", expected.name(), found.name()),
        ));
        false
    }

    fn expect(&mut self, e: ExprId, expected: Ty) -> Ty {
        let ty = self.expr(e);
        let span = self.span(e);
        self.coerce(ty, expected, span);
        ty
    }

    fn lookup(&self, sym: Symbol) -> Option<Res> {
        for scope in self.scopes.iter().rev() {
            if let Some(&l) = scope.get(&sym) {
                return Some(Res::Local(l));
            }
        }
        if let Some(&f) = self.fn_by_name.get(&sym) {
            return Some(Res::Fn(f));
        }
        Some(Res::Builtin(match self.name(sym) {
            "print" => Builtin::Print,
            "println" => Builtin::Println,
            "eprintln" => Builtin::Eprintln,
            "panic" => Builtin::Panic,
            _ => return None,
        }))
    }

    // ----- blocks and expressions ----------------------------------------

    fn block(&mut self, b: &Block) -> Ty {
        self.scopes.push(HashMap::new());
        let mut diverges = false;
        for stmt in &b.stmts {
            match stmt {
                Stmt::Let {
                    name,
                    mutable,
                    ty,
                    init,
                    ..
                } => {
                    let init_ty = self.expr(*init);
                    let local_ty = match ty {
                        Some(t) => {
                            let ann = self.resolve_type(t);
                            let span = self.span(*init);
                            self.coerce(init_ty, ann, span);
                            ann
                        }
                        None => init_ty,
                    };
                    if init_ty == Ty::Never {
                        diverges = true;
                    }
                    let local = self.new_local(*name, local_ty, *mutable);
                    self.t.let_local.insert(*init, local);
                    self.scopes.last_mut().unwrap().insert(name.sym, local);
                }
                Stmt::Expr(e) => {
                    if self.expr(*e) == Ty::Never {
                        diverges = true;
                    }
                }
            }
        }
        let ty = match b.tail {
            Some(t) => self.expr(t),
            None if diverges => Ty::Never,
            None => Ty::Unit,
        };
        self.scopes.pop();
        ty
    }

    fn expr(&mut self, e: ExprId) -> Ty {
        let ty = self.expr_inner(e);
        self.t.expr_ty[e.0 as usize] = ty;
        ty
    }

    fn unsupported(&mut self, e: ExprId, what: &str) -> Ty {
        let span = self.span(e);
        self.err(
            Diagnostic::error("E0299", format!("{what} are not supported yet"))
                .primary(span, "not supported in this version of ferro"),
        );
        Ty::Error
    }

    fn expr_inner(&mut self, e: ExprId) -> Ty {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(v) => {
                if *v > i64::MAX as u64 {
                    self.err(
                        Diagnostic::error("E0205", "integer literal is out of range for `i64`")
                            .primary(span, format!("the maximum is {}", i64::MAX)),
                    );
                }
                Ty::Int
            }
            ExprKind::Float(_) => self.unsupported(e, "float values"),
            ExprKind::Char(_) => self.unsupported(e, "char values"),
            ExprKind::Str(_) => self.unsupported(e, "string values outside of `println`"),
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Unit => Ty::Unit,
            ExprKind::Name(sym) => self.name_expr(e, *sym),
            ExprKind::Unary(op, a) => match op {
                UnOp::Neg => {
                    self.expect(*a, Ty::Int);
                    Ty::Int
                }
                UnOp::Not => {
                    let ty = self.expr(*a);
                    if !matches!(ty, Ty::Int | Ty::Bool | Ty::Error | Ty::Never) {
                        self.err(Diagnostic::error("E0202", "mismatched types").primary(
                            self.span(*a),
                            format!("expected `i64` or `bool`, found `{}`", ty.name()),
                        ));
                        return Ty::Error;
                    }
                    if ty == Ty::Never { Ty::Bool } else { ty }
                }
            },
            ExprKind::Binary(op, a, b) => self.binary(*op, *a, *b),
            ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
            ExprKind::Call(callee, args) => self.call(e, *callee, args),
            ExprKind::If(cond, then, els) => {
                self.expect(*cond, Ty::Bool);
                let then_ty = self.block(then);
                match els {
                    Some(els) => {
                        let else_ty = self.expr(*els);
                        if then_ty == Ty::Never {
                            else_ty
                        } else if else_ty == Ty::Never {
                            then_ty
                        } else {
                            let span = self.span(*els);
                            self.coerce(else_ty, then_ty, span);
                            then_ty
                        }
                    }
                    None => {
                        let span = then.tail.map(|t| self.span(t)).unwrap_or(then.span);
                        self.coerce(then_ty, Ty::Unit, span);
                        Ty::Unit
                    }
                }
            }
            ExprKind::While(cond, body) => {
                self.expect(*cond, Ty::Bool);
                self.loops.push(LoopCx {
                    kind: LoopKind::While,
                    break_ty: None,
                });
                let ty = self.block(body);
                self.loops.pop();
                self.coerce(ty, Ty::Unit, body.span);
                Ty::Unit
            }
            ExprKind::Loop(body) => {
                self.loops.push(LoopCx {
                    kind: LoopKind::Loop,
                    break_ty: None,
                });
                let ty = self.block(body);
                let cx = self.loops.pop().unwrap();
                self.coerce(ty, Ty::Unit, body.span);
                cx.break_ty.unwrap_or(Ty::Never)
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Break(value) => {
                let value_ty = value.map(|v| self.expr(v)).unwrap_or(Ty::Unit);
                let Some(cx) = self.loops.last() else {
                    self.err(
                        Diagnostic::error("E0209", "`break` outside of a loop").primary(span, ""),
                    );
                    return Ty::Never;
                };
                if value.is_some() && cx.kind == LoopKind::While {
                    self.err(
                        Diagnostic::error(
                            "E0210",
                            "`break` with a value is only allowed inside `loop`",
                        )
                        .primary(span, "cannot break with a value from `while`"),
                    );
                    return Ty::Never;
                }
                match cx.break_ty {
                    None => self.loops.last_mut().unwrap().break_ty = Some(value_ty),
                    Some(expected) => {
                        self.coerce(value_ty, expected, span);
                    }
                }
                Ty::Never
            }
            ExprKind::Continue => {
                if self.loops.is_empty() {
                    self.err(
                        Diagnostic::error("E0209", "`continue` outside of a loop")
                            .primary(span, ""),
                    );
                }
                Ty::Never
            }
            ExprKind::Return(value) => {
                let ty = value.map(|v| self.expr(v)).unwrap_or(Ty::Unit);
                let span = value.map(|v| self.span(v)).unwrap_or(span);
                self.coerce(ty, self.ret_ty, span);
                Ty::Never
            }
            ExprKind::Error => Ty::Error,
        }
    }

    fn name_expr(&mut self, e: ExprId, sym: Symbol) -> Ty {
        let span = self.span(e);
        match self.lookup(sym) {
            Some(Res::Local(l)) => {
                self.t.res.insert(e, Res::Local(l));
                self.t.local(l).ty
            }
            Some(_) => {
                let msg = format!(
                    "`{}` is a function and cannot be used as a value yet",
                    self.name(sym)
                );
                self.err(
                    Diagnostic::error("E0207", msg)
                        .primary(span, "")
                        .hint("did you mean to call it?"),
                );
                Ty::Error
            }
            None => {
                let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
                Ty::Error
            }
        }
    }

    fn binary(&mut self, op: BinOp, a: ExprId, b: ExprId) -> Ty {
        use BinOp::*;
        match op {
            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor | Shl | Shr => {
                self.expect(a, Ty::Int);
                self.expect(b, Ty::Int);
                Ty::Int
            }
            And | Or => {
                self.expect(a, Ty::Bool);
                self.expect(b, Ty::Bool);
                Ty::Bool
            }
            Eq | Ne => {
                let lt = self.expr(a);
                let lt = if lt == Ty::Never { Ty::Error } else { lt };
                self.expect(b, lt);
                Ty::Bool
            }
            Lt | Le | Gt | Ge => {
                self.expect(a, Ty::Int);
                self.expect(b, Ty::Int);
                Ty::Bool
            }
        }
    }

    fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
        let lhs_span = self.span(lhs);
        let ExprKind::Name(sym) = self.m.expr(lhs).kind else {
            self.expr(rhs);
            self.err(
                Diagnostic::error("E0213", "invalid left-hand side of assignment")
                    .primary(lhs_span, "cannot assign to this expression"),
            );
            return Ty::Unit;
        };
        let lhs_ty = self.name_expr(lhs, sym);
        self.t.expr_ty[lhs.0 as usize] = lhs_ty;
        if let Some(Res::Local(l)) = self.t.res.get(&lhs).copied() {
            let info = self.t.local(l).clone();
            if !info.mutable {
                let msg = format!("cannot assign to immutable variable `{}`", self.name(sym));
                self.err(
                    Diagnostic::error("E0208", msg)
                        .primary(lhs_span, "cannot assign")
                        .secondary(info.span, "declared here")
                        .hint("declare it with `var` to make it mutable"),
                );
            }
        }
        match op {
            Some(_) => {
                let span = lhs_span;
                self.coerce(lhs_ty, Ty::Int, span);
                self.expect(rhs, Ty::Int);
            }
            None => {
                self.expect(rhs, lhs_ty);
            }
        }
        Ty::Unit
    }

    fn call(&mut self, call: ExprId, callee: ExprId, args: &[ExprId]) -> Ty {
        let span = self.span(callee);
        let ExprKind::Name(sym) = self.m.expr(callee).kind else {
            for a in args {
                self.expr(*a);
            }
            self.err(
                Diagnostic::error("E0214", "this expression cannot be called").primary(span, ""),
            );
            return Ty::Error;
        };
        self.t.expr_ty[callee.0 as usize] = Ty::Unit;
        match self.lookup(sym) {
            None => {
                for a in args {
                    self.expr(*a);
                }
                let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                self.err(Diagnostic::error("E0201", msg).primary(span, "not found in this scope"));
                Ty::Error
            }
            Some(Res::Local(_)) => {
                for a in args {
                    self.expr(*a);
                }
                let msg = format!("`{}` is a variable, not a function", self.name(sym));
                self.err(Diagnostic::error("E0214", msg).primary(span, "not a function"));
                Ty::Error
            }
            Some(Res::Fn(id)) => {
                self.t.res.insert(callee, Res::Fn(id));
                let sig = self.t.fns[id.0 as usize].sig.clone();
                if sig.params.len() != args.len() {
                    let msg = format!(
                        "function `{}` takes {} argument(s) but {} were supplied",
                        self.name(sym),
                        sig.params.len(),
                        args.len()
                    );
                    let call_span = self.span(call);
                    self.err(Diagnostic::error("E0203", msg).primary(call_span, ""));
                }
                for (i, a) in args.iter().enumerate() {
                    match sig.params.get(i) {
                        Some(&p) => {
                            self.expect(*a, p);
                        }
                        None => {
                            self.expr(*a);
                        }
                    }
                }
                sig.ret
            }
            Some(Res::Builtin(b)) => {
                self.t.res.insert(callee, Res::Builtin(b));
                self.builtin_call(call, b, sym, args)
            }
        }
    }

    fn builtin_call(&mut self, call: ExprId, b: Builtin, sym: Symbol, args: &[ExprId]) -> Ty {
        let call_span = self.span(call);
        let fname = self.name(sym).to_string();
        let lit = args.first().and_then(|a| match &self.m.expr(*a).kind {
            ExprKind::Str(s) => Some(s.clone()),
            _ => None,
        });
        let Some(lit) = lit else {
            for a in args {
                self.expr(*a);
            }
            self.err(
                Diagnostic::error(
                    "E0215",
                    format!("the first argument to `{fname}` must be a string literal"),
                )
                .primary(call_span, ""),
            );
            return if b == Builtin::Panic {
                Ty::Never
            } else {
                Ty::Unit
            };
        };
        self.t.expr_ty[args[0].0 as usize] = Ty::Unit;
        let fmt_span = self.span(args[0]);
        if b == Builtin::Panic {
            for a in &args[1..] {
                self.expr(*a);
            }
            if args.len() != 1 {
                self.err(
                    Diagnostic::error("E0217", "`panic` takes exactly one string literal")
                        .primary(call_span, ""),
                );
            }
            return Ty::Never;
        }
        let pieces = match parse_format(&lit) {
            Ok(p) => p,
            Err(msg) => {
                for a in &args[1..] {
                    self.expr(*a);
                }
                self.err(
                    Diagnostic::error("E0216", format!("invalid format string: {msg}"))
                        .primary(fmt_span, ""),
                );
                return Ty::Unit;
            }
        };
        let placeholders = pieces.iter().filter(|p| **p == FmtPiece::Arg).count();
        if placeholders != args.len() - 1 {
            self.err(
                Diagnostic::error(
                    "E0217",
                    format!("format string has {placeholders} placeholder(s) but {} argument(s) were supplied", args.len() - 1),
                )
                .primary(call_span, ""),
            );
        }
        for a in &args[1..] {
            let ty = self.expr(*a);
            if ty == Ty::Unit {
                let span = self.span(*a);
                self.err(Diagnostic::error("E0218", "`()` cannot be formatted").primary(span, ""));
            }
        }
        self.t.fmt.insert(call, pieces);
        Ty::Unit
    }
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p ferro_sema && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: `test result: ok. 7 passed`, with no clippy warnings and no formatting changes.

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock crates/ferro_sema
git commit -m "feat(sema): name resolution, local type inference, format-string checking"
```

---

### Task 5: FIR and lowering (`ferro_fir`)

Defines FIR, a control-flow graph per function, and lowers AST + `Tables` into it. `&&`/`||` become branches. Variables used as non-final operands are copied into temporaries first, so evaluation order is preserved.

**Files:**
- Create: `crates/ferro_fir/Cargo.toml`
- Create: `crates/ferro_fir/src/lib.rs`
- Create: `crates/ferro_fir/src/fir.rs`
- Create: `crates/ferro_fir/src/lower.rs`
- Create: `crates/ferro_fir/src/pretty.rs`

**Interfaces:**
- Consumes: Task 4: `Tables`, `Ty`, `FmtPiece`, `Res`, `Builtin`, `FnId`, `LocalId`, `check`. Task 3: `ast::*`, `parse`, `Interner`.
- Produces:
  - `Local(u32)` (`Local(0)` is the return value, `1..=param_count` are the parameters), `BlockId(u32)` and `Place { local }`
  - `Const::{Int(i64), Bool, Unit}`, `Operand::{Copy(Place), Const}` and `Rvalue::{Use, Binary(BinOp, a, b), Unary(UnOp, a)}`
  - `Statement { kind: StatementKind::Assign(Place, Rvalue), span }`
  - `Callee::{Fn(usize), Print { pieces, newline, stderr }, Panic { message }}`
  - `Terminator::{Goto, Branch { cond, then_bb, else_bb }, Call { callee, args, dest, target: Option<BlockId>, span }, Return, Unreachable}`
  - `BasicBlock { stmts, term }`, `LocalDecl { ty, name }`, `FirFn { name, param_count, ret_ty, locals, blocks }` (with `local_ty`, `operand_ty`) and `FirModule { fns, main }`
  - `lower_module(&Module, &Tables, &Interner) -> FirModule`, which requires a module that type-checked without errors
  - `pretty_fn(&FirModule, &FirFn) -> String`

- [ ] **Step 1: Write the failing tests**

Create each file below containing **only** its test module for now. The implementation goes above it in a later step.

`crates/ferro_fir/src/pretty.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use super::*;
    use crate::lower_module;

    fn lower(src: &str) -> FirModule {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        lower_module(&m, &t, &interner)
    }

    fn pretty(src: &str, fn_index: usize) -> String {
        let m = lower(src);
        pretty_fn(&m, &m.fns[fn_index])
    }

    #[test]
    fn straight_line_code() {
        let got = pretty(
            "fn add(a: int, b: int) -> int {\n  let c = a + b\n  c * 2\n}\nfn main() {}",
            0,
        );
        let expected = "\
fn add(_1: i64, _2: i64) -> i64 {
    let _3: i64 // c
    let _4: i64
    let _5: i64
  bb0:
    _4 = _1
    _3 = _4 + _2
    _5 = _3
    _0 = _5 * 2
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn if_else_and_calls() {
        let got = pretty(
            "fn f(x: int) -> int { if x < 0 { neg(x) } else { x } }\nfn neg(x: int) -> int { -x }\nfn main() {}",
            0,
        );
        let expected = "\
fn f(_1: i64) -> i64 {
    let _2: bool
    let _3: i64
  bb0:
    _3 = _1
    _2 = _3 < 0
    branch _2 -> bb1, bb2
  bb1:
    _0 = neg(_1) -> bb4
  bb2:
    _0 = _1
    goto bb3
  bb3:
    return
  bb4:
    goto bb3
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn loops_breaks_and_short_circuit() {
        let got = pretty(
            "fn main() {\n  var i = 0\n  while i < 3 && true { i += 1 }\n  println(\"{}\", i)\n}",
            0,
        );
        let expected = "\
fn main() -> () {
    let _1: i64 // i
    let _2: ()
    let _3: bool
    let _4: bool
    let _5: i64
    let _6: ()
  bb0:
    _1 = 0
    goto bb1
  bb1:
    _5 = _1
    _4 = _5 < 3
    branch _4 -> bb4, bb5
  bb2:
    _1 = _1 + 1
    _6 = ()
    goto bb1
  bb3:
    _2 = ()
    _0 = println[1 pieces](_1) -> bb7
  bb4:
    _3 = true
    goto bb6
  bb5:
    _3 = false
    goto bb6
  bb6:
    branch _3 -> bb2, bb3
  bb7:
    return
}
";
        assert_eq!(got, expected);
    }

    #[test]
    fn loop_with_break_value() {
        let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
        let expected = "\
fn f() -> i64 {
    let _1: ()
  bb0:
    goto bb1
  bb1:
    _0 = 7
    goto bb2
  bb2:
    return
  bb3:
    goto bb1
}
";
        assert_eq!(got, expected);
    }
}
```

Then create the manifests and module roots, so the crate is wired up and the tests can be compiled:

`crates/ferro_fir/Cargo.toml`:

```toml
[package]
name = "ferro_fir"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
ferro_diag.workspace = true
ferro_syntax.workspace = true
ferro_sema.workspace = true
```

`crates/ferro_fir/src/lib.rs`:

```rust
//! FIR (Ferro IR): a control-flow graph per function with explicit places,
//! operands and terminators. Every backend consumes FIR.

mod fir;
mod lower;
mod pretty;

pub use fir::*;
pub use lower::lower_module;
pub use pretty::pretty_fn;
```

- [ ] **Step 2: Run the tests and confirm they fail**

Run: `cargo test -p ferro_fir`
Expected: FAIL (compile errors: `lower_module` and `pretty_fn` are not defined yet).

- [ ] **Step 3: Write the implementation**

`crates/ferro_fir/src/fir.rs`:

```rust
use ferro_diag::Span;
pub use ferro_sema::{FmtPiece, Ty};
pub use ferro_syntax::ast::{BinOp, UnOp};

/// A local slot. `Local(0)` is the return value; `Local(1..=param_count)`
/// are the parameters; the rest are `let` bindings and temporaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Local(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);

/// A memory location. Plan 2 adds field and index projections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub local: Local,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Const {
    Int(i64),
    Bool(bool),
    Unit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Copy(Place),
    Const(Const),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Never `And`/`Or`: those are lowered to branches.
    Binary(BinOp, Operand, Operand),
    Unary(UnOp, Operand),
}

#[derive(Clone, Debug)]
pub struct Statement {
    pub kind: StatementKind,
    /// Source location, used for overflow and division panics.
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StatementKind {
    Assign(Place, Rvalue),
}

#[derive(Clone, Debug)]
pub enum Callee {
    /// Index into `FirModule::fns`.
    Fn(usize),
    Print {
        pieces: Vec<FmtPiece>,
        newline: bool,
        stderr: bool,
    },
    Panic {
        message: String,
    },
}

#[derive(Clone, Debug)]
pub enum Terminator {
    Goto(BlockId),
    Branch {
        cond: Operand,
        then_bb: BlockId,
        else_bb: BlockId,
    },
    /// `target` is `None` for calls that never return (`panic`).
    Call {
        callee: Callee,
        args: Vec<Operand>,
        dest: Place,
        target: Option<BlockId>,
        span: Span,
    },
    Return,
    Unreachable,
}

#[derive(Clone, Debug)]
pub struct BasicBlock {
    pub stmts: Vec<Statement>,
    pub term: Terminator,
}

#[derive(Clone, Debug)]
pub struct LocalDecl {
    pub ty: Ty,
    /// Source name for user variables; `None` for temporaries.
    pub name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FirFn {
    pub name: String,
    pub param_count: usize,
    pub ret_ty: Ty,
    pub locals: Vec<LocalDecl>,
    pub blocks: Vec<BasicBlock>,
}

impl FirFn {
    pub fn local_ty(&self, l: Local) -> Ty {
        self.locals[l.0 as usize].ty
    }

    pub fn operand_ty(&self, op: &Operand) -> Ty {
        match op {
            Operand::Copy(p) => self.local_ty(p.local),
            Operand::Const(Const::Int(_)) => Ty::Int,
            Operand::Const(Const::Bool(_)) => Ty::Bool,
            Operand::Const(Const::Unit) => Ty::Unit,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FirModule {
    pub fns: Vec<FirFn>,
    /// Index of `main` in `fns`.
    pub main: usize,
}
```

`crates/ferro_fir/src/lower.rs`:

```rust
//! AST + `Tables` -> FIR.
//!
//! Every expression is lowered with `lower_into(dest, expr)`, which writes the
//! expression's value into `dest`. After a diverging terminator (`return`,
//! `break`, `continue`, `panic`) lowering continues in a fresh block that has
//! no predecessors; such dead blocks end in `Unreachable` unless code after
//! them adds a terminator.

use std::collections::HashMap;

use ferro_diag::Span;
use ferro_sema::{Builtin, FnId, LocalId, Res, Tables};
use ferro_syntax::Interner;
use ferro_syntax::ast::{self, ExprId, ExprKind, Item, Module};

use crate::fir::*;

pub fn lower_module(m: &Module, t: &Tables, interner: &Interner) -> FirModule {
    let fns = m
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let Item::Fn(decl) = item;
            FnLowerer::new(m, t, interner, FnId(i as u32)).lower(decl)
        })
        .collect();
    let main = t.main_fn.expect("lowering requires a checked `main`").0 as usize;
    FirModule { fns, main }
}

struct LoopFrame {
    break_bb: BlockId,
    continue_bb: BlockId,
    /// Where `break value` writes; `None` for `while` loops.
    dest: Option<Place>,
}

struct FnLowerer<'a> {
    m: &'a Module,
    t: &'a Tables,
    interner: &'a Interner,
    id: FnId,
    locals: Vec<LocalDecl>,
    blocks: Vec<BasicBlock>,
    cur: BlockId,
    local_map: HashMap<LocalId, Local>,
    loops: Vec<LoopFrame>,
}

const RETURN_PLACE: Place = Place { local: Local(0) };

impl<'a> FnLowerer<'a> {
    fn new(m: &'a Module, t: &'a Tables, interner: &'a Interner, id: FnId) -> Self {
        FnLowerer {
            m,
            t,
            interner,
            id,
            locals: vec![],
            blocks: vec![],
            cur: BlockId(0),
            local_map: HashMap::new(),
            loops: vec![],
        }
    }

    fn lower(mut self, decl: &ast::FnDecl) -> FirFn {
        let info = &self.t.fns[self.id.0 as usize];
        self.locals.push(LocalDecl {
            ty: info.sig.ret,
            name: None,
        });
        for &p in &info.params {
            let l = self.t.local(p);
            let local = self.new_local(l.ty, Some(self.interner.get(l.name).to_string()));
            self.local_map.insert(p, local);
        }
        self.cur = self.new_block();
        self.lower_block_into(RETURN_PLACE, &decl.body);
        self.terminate(Terminator::Return);
        FirFn {
            name: self.interner.get(info.name).to_string(),
            param_count: info.params.len(),
            ret_ty: info.sig.ret,
            locals: self.locals,
            blocks: self.blocks,
        }
    }

    // ----- builders ------------------------------------------------------

    fn new_local(&mut self, ty: Ty, name: Option<String>) -> Local {
        self.locals.push(LocalDecl { ty, name });
        Local(self.locals.len() as u32 - 1)
    }

    fn temp(&mut self, ty: Ty) -> Place {
        Place {
            local: self.new_local(ty, None),
        }
    }

    fn new_block(&mut self) -> BlockId {
        self.blocks.push(BasicBlock {
            stmts: vec![],
            term: Terminator::Unreachable,
        });
        BlockId(self.blocks.len() as u32 - 1)
    }

    fn assign(&mut self, place: Place, rvalue: Rvalue, span: Span) {
        let stmt = Statement {
            kind: StatementKind::Assign(place, rvalue),
            span,
        };
        self.blocks[self.cur.0 as usize].stmts.push(stmt);
    }

    fn assign_unit(&mut self, place: Place, span: Span) {
        self.assign(place, Rvalue::Use(Operand::Const(Const::Unit)), span);
    }

    /// Ends the current block. The caller must `switch_to` a block next.
    fn terminate(&mut self, term: Terminator) {
        self.blocks[self.cur.0 as usize].term = term;
    }

    fn switch_to(&mut self, bb: BlockId) {
        self.cur = bb;
    }

    /// Terminates the current block and continues in a fresh, unreachable one.
    fn diverge(&mut self, term: Terminator) {
        self.terminate(term);
        let dead = self.new_block();
        self.switch_to(dead);
    }

    fn goto(&mut self, target: BlockId) {
        self.terminate(Terminator::Goto(target));
    }

    // ----- lowering ------------------------------------------------------

    fn lower_block_into(&mut self, dest: Place, b: &ast::Block) {
        for stmt in &b.stmts {
            match stmt {
                ast::Stmt::Let { name, init, .. } => {
                    let id = self.t.let_local[init];
                    let ty = self.t.local(id).ty;
                    let local = self.new_local(ty, Some(self.interner.get(name.sym).to_string()));
                    self.local_map.insert(id, local);
                    self.lower_into(Place { local }, *init);
                }
                ast::Stmt::Expr(e) => {
                    let tmp = self.temp(self.t.ty(*e));
                    self.lower_into(tmp, *e);
                }
            }
        }
        match b.tail {
            Some(tail) => self.lower_into(dest, tail),
            None => {
                if self.locals[dest.local.0 as usize].ty == Ty::Unit {
                    self.assign_unit(dest, b.span);
                }
            }
        }
    }

    /// Lowers `e` to an operand. Literals become constants and variables
    /// are read in place; everything else is computed into a temporary.
    fn operand(&mut self, e: ExprId) -> Operand {
        match &self.m.expr(e).kind {
            ExprKind::Int(v) => Operand::Const(Const::Int(*v as i64)),
            ExprKind::Bool(b) => Operand::Const(Const::Bool(*b)),
            ExprKind::Unit => Operand::Const(Const::Unit),
            ExprKind::Name(_) => Operand::Copy(self.place_of_name(e)),
            _ => {
                let tmp = self.temp(self.t.ty(e));
                self.lower_into(tmp, e);
                Operand::Copy(tmp)
            }
        }
    }

    /// Like `operand`, but copies variables into a temporary so the value is
    /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
    fn stable_operand(&mut self, e: ExprId) -> Operand {
        match self.operand(e) {
            Operand::Copy(p) if matches!(self.m.expr(e).kind, ExprKind::Name(_)) => {
                let tmp = self.temp(self.locals[p.local.0 as usize].ty);
                self.assign(tmp, Rvalue::Use(Operand::Copy(p)), self.m.expr(e).span);
                Operand::Copy(tmp)
            }
            op => op,
        }
    }

    /// Lowers a list of operands left to right; all but the last are stable.
    fn operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
        let n = es.len();
        es.iter()
            .enumerate()
            .map(|(i, &e)| {
                if i + 1 < n {
                    self.stable_operand(e)
                } else {
                    self.operand(e)
                }
            })
            .collect()
    }

    fn place_of_name(&self, e: ExprId) -> Place {
        match self.t.res.get(&e) {
            Some(Res::Local(id)) => Place {
                local: self.local_map[id],
            },
            other => panic!("name expression {e:?} does not resolve to a local: {other:?}"),
        }
    }

    fn lower_into(&mut self, dest: Place, e: ExprId) {
        let span = self.m.expr(e).span;
        match &self.m.expr(e).kind {
            ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Unit | ExprKind::Name(_) => {
                let op = self.operand(e);
                self.assign(dest, Rvalue::Use(op), span);
            }
            ExprKind::Unary(op, a) => {
                let a = self.operand(*a);
                self.assign(dest, Rvalue::Unary(*op, a), span);
            }
            ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
            ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
            ExprKind::Binary(op, a, b) => {
                let ops = self.operands(&[*a, *b]);
                let [l, r] = <[Operand; 2]>::try_from(ops).unwrap();
                self.assign(dest, Rvalue::Binary(*op, l, r), span);
            }
            ExprKind::Assign(op, lhs, rhs) => {
                let place = self.place_of_name(*lhs);
                let value = self.operand(*rhs);
                let rvalue = match op {
                    None => Rvalue::Use(value),
                    Some(op) => Rvalue::Binary(*op, Operand::Copy(place), value),
                };
                self.assign(place, rvalue, span);
                self.assign_unit(dest, span);
            }
            ExprKind::Call(callee, args) => self.call(dest, e, *callee, args),
            ExprKind::If(cond, then, els) => {
                let cond = self.operand(*cond);
                let then_bb = self.new_block();
                let else_bb = self.new_block();
                let join = self.new_block();
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb,
                    else_bb,
                });
                self.switch_to(then_bb);
                self.lower_block_into(dest, then);
                self.goto(join);
                self.switch_to(else_bb);
                match els {
                    Some(els) => self.lower_into(dest, *els),
                    None => self.assign_unit(dest, span),
                }
                self.goto(join);
                self.switch_to(join);
            }
            ExprKind::While(cond, body) => {
                let head = self.new_block();
                let body_bb = self.new_block();
                let exit = self.new_block();
                self.goto(head);
                self.switch_to(head);
                let cond = self.operand(*cond);
                self.terminate(Terminator::Branch {
                    cond,
                    then_bb: body_bb,
                    else_bb: exit,
                });
                self.switch_to(body_bb);
                self.loops.push(LoopFrame {
                    break_bb: exit,
                    continue_bb: head,
                    dest: None,
                });
                let tmp = self.temp(Ty::Unit);
                self.lower_block_into(tmp, body);
                self.loops.pop();
                self.goto(head);
                self.switch_to(exit);
                self.assign_unit(dest, span);
            }
            ExprKind::Loop(body) => {
                let body_bb = self.new_block();
                let exit = self.new_block();
                self.goto(body_bb);
                self.switch_to(body_bb);
                self.loops.push(LoopFrame {
                    break_bb: exit,
                    continue_bb: body_bb,
                    dest: Some(dest),
                });
                let tmp = self.temp(Ty::Unit);
                self.lower_block_into(tmp, body);
                self.loops.pop();
                self.goto(body_bb);
                self.switch_to(exit);
            }
            ExprKind::Block(b) => self.lower_block_into(dest, b),
            ExprKind::Break(value) => {
                let frame = self
                    .loops
                    .last()
                    .expect("`break` outside loop after type checking");
                let (break_bb, loop_dest) = (frame.break_bb, frame.dest);
                match (value, loop_dest) {
                    (Some(v), Some(d)) => self.lower_into(d, *v),
                    (None, Some(d)) if self.locals[d.local.0 as usize].ty == Ty::Unit => {
                        self.assign_unit(d, span)
                    }
                    _ => {}
                }
                self.diverge(Terminator::Goto(break_bb));
            }
            ExprKind::Continue => {
                let target = self
                    .loops
                    .last()
                    .expect("`continue` outside loop after type checking")
                    .continue_bb;
                self.diverge(Terminator::Goto(target));
            }
            ExprKind::Return(value) => {
                match value {
                    Some(v) => self.lower_into(RETURN_PLACE, *v),
                    None => self.assign_unit(RETURN_PLACE, span),
                }
                self.diverge(Terminator::Return);
            }
            ExprKind::Float(_) | ExprKind::Char(_) | ExprKind::Str(_) | ExprKind::Error => {
                panic!(
                    "unexpected expression in lowering at {span:?}; type checking should have rejected it"
                )
            }
        }
    }

    /// `a && b` (is_and) or `a || b`, evaluating `b` only when needed.
    fn short_circuit(&mut self, dest: Place, a: ExprId, b: ExprId, is_and: bool) {
        let span = self.m.expr(b).span;
        let cond = self.operand(a);
        let rhs_bb = self.new_block();
        let short_bb = self.new_block();
        let join = self.new_block();
        let (then_bb, else_bb) = if is_and {
            (rhs_bb, short_bb)
        } else {
            (short_bb, rhs_bb)
        };
        self.terminate(Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        });
        self.switch_to(rhs_bb);
        self.lower_into(dest, b);
        self.goto(join);
        self.switch_to(short_bb);
        self.assign(
            dest,
            Rvalue::Use(Operand::Const(Const::Bool(!is_and))),
            span,
        );
        self.goto(join);
        self.switch_to(join);
    }

    fn call(&mut self, dest: Place, call: ExprId, callee: ExprId, args: &[ExprId]) {
        let span = self.m.expr(call).span;
        let (callee, args) = match self.t.res[&callee] {
            Res::Fn(id) => (Callee::Fn(id.0 as usize), self.operands(args)),
            Res::Builtin(Builtin::Panic) => {
                let ExprKind::Str(message) = &self.m.expr(args[0]).kind else {
                    unreachable!("panic argument checked to be a string literal")
                };
                let callee = Callee::Panic {
                    message: message.clone(),
                };
                self.diverge(Terminator::Call {
                    callee,
                    args: vec![],
                    dest,
                    target: None,
                    span,
                });
                return;
            }
            Res::Builtin(b) => {
                let pieces = self.t.fmt[&call].clone();
                let callee = Callee::Print {
                    pieces,
                    newline: b != Builtin::Print,
                    stderr: b == Builtin::Eprintln,
                };
                (callee, self.operands(&args[1..]))
            }
            Res::Local(_) => unreachable!("calling a local is rejected by type checking"),
        };
        let next = self.new_block();
        self.terminate(Terminator::Call {
            callee,
            args,
            dest,
            target: Some(next),
            span,
        });
        self.switch_to(next);
    }
}
```

`crates/ferro_fir/src/pretty.rs` (everything above the test module):

```rust
//! Human-readable FIR dump, used by tests and `ferro build --emit=fir` later.

use std::fmt::Write;

use crate::fir::*;

fn operand(op: &Operand) -> String {
    match op {
        Operand::Copy(p) => format!("_{}", p.local.0),
        Operand::Const(Const::Int(v)) => v.to_string(),
        Operand::Const(Const::Bool(b)) => b.to_string(),
        Operand::Const(Const::Unit) => "()".to_string(),
    }
}

fn rvalue(rv: &Rvalue) -> String {
    match rv {
        Rvalue::Use(op) => operand(op),
        Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
        Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
    }
}

pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
    let mut out = String::new();
    let params: Vec<String> = (1..=f.param_count)
        .map(|i| format!("_{i}: {}", f.locals[i].ty.name()))
        .collect();
    let _ = writeln!(
        out,
        "fn {}({}) -> {} {{",
        f.name,
        params.join(", "),
        f.ret_ty.name()
    );
    for (i, l) in f.locals.iter().enumerate().skip(f.param_count + 1) {
        let name = l
            .name
            .as_ref()
            .map(|n| format!(" // {n}"))
            .unwrap_or_default();
        let _ = writeln!(out, "    let _{i}: {}{name}", l.ty.name());
    }
    for (i, bb) in f.blocks.iter().enumerate() {
        let _ = writeln!(out, "  bb{i}:");
        for s in &bb.stmts {
            let StatementKind::Assign(p, rv) = &s.kind;
            let _ = writeln!(out, "    _{} = {}", p.local.0, rvalue(rv));
        }
        let term = match &bb.term {
            Terminator::Goto(t) => format!("goto bb{}", t.0),
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                format!(
                    "branch {} -> bb{}, bb{}",
                    operand(cond),
                    then_bb.0,
                    else_bb.0
                )
            }
            Terminator::Call {
                callee,
                args,
                dest,
                target,
                ..
            } => {
                let args: Vec<String> = args.iter().map(operand).collect();
                let name = match callee {
                    Callee::Fn(i) => m.fns[*i].name.clone(),
                    Callee::Print {
                        pieces,
                        newline,
                        stderr,
                    } => {
                        let kind = match (newline, stderr) {
                            (_, true) => "eprintln",
                            (true, false) => "println",
                            (false, false) => "print",
                        };
                        format!("{kind}[{} pieces]", pieces.len())
                    }
                    Callee::Panic { message } => format!("panic[{message:?}]"),
                };
                let target = target.map(|t| format!(" -> bb{}", t.0)).unwrap_or_default();
                format!(
                    "_{} = {}({}){}",
                    dest.local.0,
                    name,
                    args.join(", "),
                    target
                )
            }
            Terminator::Return => "return".to_string(),
            Terminator::Unreachable => "unreachable".to_string(),
        };
        let _ = writeln!(out, "    {term}");
    }
    out.push_str("}\n");
    out
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p ferro_fir && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: `test result: ok. 4 passed`, with no clippy warnings and no formatting changes.

- [ ] **Step 5: Commit**

```bash
git add Cargo.lock crates/ferro_fir
git commit -m "feat(fir): control-flow-graph IR and AST lowering"
```

---

### Task 6: C runtime and C codegen

`ferro_runtime` embeds a small C runtime with panics, printing, and checked or wrapping arithmetic written in portable C, so it also works with `tcc`. `ferro_codegen_c` turns each FIR basic block into a C label followed by statements and a `goto`.

**Files:**
- Create: `crates/ferro_runtime/Cargo.toml`
- Create: `crates/ferro_runtime/src/lib.rs`
- Create: `crates/ferro_runtime/c/ferro_rt.h`
- Create: `crates/ferro_runtime/c/ferro_rt.c`
- Create: `crates/ferro_codegen_c/Cargo.toml`
- Create: `crates/ferro_codegen_c/src/lib.rs`

**Interfaces:**
- Consumes: Task 5: all `ferro_fir` types. Task 1: `SourceFile::location`, `Span`.
- Produces:
  - `ferro_runtime::{HEADER_NAME, SOURCE_NAME, HEADER, SOURCE}` (`&'static str`)
  - C runtime functions: `ferro_panic(msg, loc)` (exits with code 101); `ferro_write_str`, `ferro_write_i64`, `ferro_write_bool` and `ferro_write_newline`; and `ferro_add`, `ferro_sub`, `ferro_mul`, `ferro_div`, `ferro_rem`, `ferro_neg`, `ferro_shl` and `ferro_shr`, which are controlled by `FERRO_CHECKED`
  - `ferro_codegen_c::CodegenOptions { checked: bool }`, `generate(&FirModule, &SourceFile, &CodegenOptions) -> String` and `c_string(&str) -> String`
  - Naming in the generated C: a Ferro function `foo` becomes `static T f_foo(...)`, locals are `_N`, blocks are labels `bbN:;`, and C's `main` calls `f_main()`.

- [ ] **Step 1: Write the failing tests**

Create each file below containing **only** its test module for now. The implementation goes above it in a later step.

`crates/ferro_codegen_c/src/lib.rs` (test module, at the bottom of the file):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_string_escapes() {
        assert_eq!(c_string("hi"), "\"hi\"");
        assert_eq!(c_string("a\"b\\c\n"), "\"a\\042b\\134c\\012\"");
        assert_eq!(c_string("??="), "\"\\077\\077=\"");
        assert_eq!(c_string("é"), "\"\\303\\251\"");
    }
}
```

Then create the manifests and module roots, so the crate is wired up and the tests can be compiled:

`crates/ferro_runtime/Cargo.toml`:

```toml
[package]
name = "ferro_runtime"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
```

`crates/ferro_runtime/src/lib.rs`:

```rust
//! The C runtime linked into every Ferro program. The driver writes these
//! files next to the generated C and compiles them together.

pub const HEADER_NAME: &str = "ferro_rt.h";
pub const SOURCE_NAME: &str = "ferro_rt.c";
pub const HEADER: &str = include_str!("../c/ferro_rt.h");
pub const SOURCE: &str = include_str!("../c/ferro_rt.c");
```

`crates/ferro_codegen_c/Cargo.toml`:

```toml
[package]
name = "ferro_codegen_c"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
ferro_diag.workspace = true
ferro_sema.workspace = true
ferro_fir.workspace = true
```

- [ ] **Step 2: Run the tests and confirm they fail**

Run: `cargo test -p ferro_codegen_c`
Expected: FAIL (compile error: `c_string` is not defined yet).

- [ ] **Step 3: Write the implementation**

`crates/ferro_runtime/c/ferro_rt.h`:

```c
/* Ferro runtime. Arithmetic helpers implement Rust-style semantics:
 * with FERRO_CHECKED=1 (debug builds) overflow panics; with 0 (release)
 * it wraps. Division by zero always panics. */
#ifndef FERRO_RT_H
#define FERRO_RT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#ifndef FERRO_CHECKED
#define FERRO_CHECKED 1
#endif

typedef uint8_t ferro_unit;

_Noreturn void ferro_panic(const char *msg, const char *loc);
void ferro_write_str(FILE *f, const char *s, size_t len);
void ferro_write_i64(FILE *f, int64_t v);
void ferro_write_bool(FILE *f, bool v);
void ferro_write_newline(FILE *f);

static inline int64_t ferro_wrap(uint64_t v) { return (int64_t)v; }

static inline int64_t ferro_add(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b))
        ferro_panic("attempt to add with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a + (uint64_t)b);
}

static inline int64_t ferro_sub(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b))
        ferro_panic("attempt to subtract with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a - (uint64_t)b);
}

static inline int64_t ferro_mul(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    bool overflow;
    if (a > 0) {
        overflow = b > 0 ? a > INT64_MAX / b : b < INT64_MIN / a;
    } else {
        overflow = b > 0 ? a < INT64_MIN / b : (a != 0 && b < INT64_MAX / a);
    }
    if (overflow) ferro_panic("attempt to multiply with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a * (uint64_t)b);
}

static inline int64_t ferro_div(int64_t a, int64_t b, const char *loc) {
    if (b == 0) ferro_panic("attempt to divide by zero", loc);
    if (a == INT64_MIN && b == -1) {
#if FERRO_CHECKED
        ferro_panic("attempt to divide with overflow", loc);
#endif
        return INT64_MIN;
    }
    return a / b;
}

static inline int64_t ferro_rem(int64_t a, int64_t b, const char *loc) {
    if (b == 0) ferro_panic("attempt to calculate the remainder with a divisor of zero", loc);
    if (a == INT64_MIN && b == -1) {
#if FERRO_CHECKED
        ferro_panic("attempt to calculate the remainder with overflow", loc);
#endif
        return 0;
    }
    return a % b;
}

static inline int64_t ferro_neg(int64_t a, const char *loc) {
    if (a == INT64_MIN) {
#if FERRO_CHECKED
        ferro_panic("attempt to negate with overflow", loc);
#endif
        return INT64_MIN;
    }
    (void)loc;
    return -a;
}

static inline int64_t ferro_shl(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if (b < 0 || b >= 64) ferro_panic("attempt to shift left with overflow", loc);
#endif
    (void)loc;
    return ferro_wrap((uint64_t)a << (b & 63));
}

static inline int64_t ferro_shr(int64_t a, int64_t b, const char *loc) {
#if FERRO_CHECKED
    if (b < 0 || b >= 64) ferro_panic("attempt to shift right with overflow", loc);
#endif
    (void)loc;
    /* Arithmetic shift written portably: right-shifting a negative signed
     * value is implementation-defined in C. */
    uint64_t s = (uint64_t)(b & 63);
    return a < 0 ? ~(int64_t)(~(uint64_t)a >> s) : (int64_t)((uint64_t)a >> s);
}

#endif
```

`crates/ferro_runtime/c/ferro_rt.c`:

```c
#include "ferro_rt.h"

#include <inttypes.h>
#include <stdlib.h>

void ferro_panic(const char *msg, const char *loc) {
    fflush(stdout);
    fprintf(stderr, "panic at %s: %s\n", loc, msg);
    exit(101);
}

void ferro_write_str(FILE *f, const char *s, size_t len) { fwrite(s, 1, len, f); }

void ferro_write_i64(FILE *f, int64_t v) { fprintf(f, "%" PRId64, v); }

void ferro_write_bool(FILE *f, bool v) { fputs(v ? "true" : "false", f); }

void ferro_write_newline(FILE *f) { fputc('\n', f); }
```

`crates/ferro_codegen_c/src/lib.rs` (everything above the test module):

```rust
//! FIR -> C11. The output `#include`s `ferro_rt.h` from `ferro_runtime`.

use std::fmt::Write;

use ferro_diag::{SourceFile, Span};
use ferro_fir::*;

pub struct CodegenOptions {
    /// Panic on integer overflow (debug builds). When false, arithmetic wraps.
    pub checked: bool,
}

pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> String {
    let mut out = String::new();
    out.push_str("/* Generated by ferro. Do not edit. */\n");
    let _ = writeln!(out, "#define FERRO_CHECKED {}", opts.checked as u8);
    out.push_str("#include \"ferro_rt.h\"\n\n");
    for f in &m.fns {
        let _ = writeln!(out, "{};", signature(f));
    }
    out.push('\n');
    for f in &m.fns {
        FnGen {
            m,
            f,
            file,
            out: &mut out,
        }
        .emit();
    }
    let _ = writeln!(
        out,
        "int main(void) {{\n    f_{}();\n    return 0;\n}}",
        m.fns[m.main].name
    );
    out
}

fn c_type(ty: Ty) -> &'static str {
    match ty {
        Ty::Int => "int64_t",
        Ty::Bool => "bool",
        Ty::Unit | Ty::Never | Ty::Error => "ferro_unit",
    }
}

fn signature(f: &FirFn) -> String {
    let params: Vec<String> = (1..=f.param_count)
        .map(|i| format!("{} _{i}", c_type(f.locals[i].ty)))
        .collect();
    let params = if params.is_empty() {
        "void".to_string()
    } else {
        params.join(", ")
    };
    format!("static {} f_{}({})", c_type(f.ret_ty), f.name, params)
}

/// A C string literal for arbitrary bytes. Non-printable bytes, quotes,
/// backslashes and `?` (trigraphs) use 3-digit octal escapes, which can't
/// swallow following characters the way `\x` escapes can.
pub fn c_string(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        if (0x20..0x7f).contains(&b) && !matches!(b, b'"' | b'\\' | b'?') {
            out.push(b as char);
        } else {
            let _ = write!(out, "\\{b:03o}");
        }
    }
    out.push('"');
    out
}

struct FnGen<'a> {
    m: &'a FirModule,
    f: &'a FirFn,
    file: &'a SourceFile,
    out: &'a mut String,
}

impl FnGen<'_> {
    fn emit(&mut self) {
        let _ = writeln!(self.out, "{} {{", signature(self.f));
        for (i, l) in self.f.locals.iter().enumerate() {
            if i >= 1 && i <= self.f.param_count {
                continue;
            }
            let _ = writeln!(self.out, "    {} _{i};", c_type(l.ty));
        }
        for (i, bb) in self.f.blocks.iter().enumerate() {
            let _ = writeln!(self.out, "bb{i}:;");
            for s in &bb.stmts {
                self.statement(s);
            }
            self.terminator(&bb.term);
        }
        self.out.push_str("}\n\n");
    }

    fn loc(&self, span: Span) -> String {
        c_string(&self.file.location(span.lo))
    }

    fn operand(&self, op: &Operand) -> String {
        match op {
            Operand::Copy(p) => format!("_{}", p.local.0),
            Operand::Const(Const::Int(i64::MIN)) => "INT64_MIN".to_string(),
            Operand::Const(Const::Int(v)) => format!("INT64_C({v})"),
            Operand::Const(Const::Bool(b)) => b.to_string(),
            Operand::Const(Const::Unit) => "0".to_string(),
        }
    }

    fn rvalue(&self, rv: &Rvalue, span: Span) -> String {
        match rv {
            Rvalue::Use(op) => self.operand(op),
            Rvalue::Unary(UnOp::Neg, a) => {
                format!("ferro_neg({}, {})", self.operand(a), self.loc(span))
            }
            Rvalue::Unary(UnOp::Not, a) => {
                let prefix = if self.f.operand_ty(a) == Ty::Bool {
                    "!"
                } else {
                    "~"
                };
                format!("{prefix}{}", self.operand(a))
            }
            Rvalue::Binary(op, a, b) => {
                let (a, b) = (self.operand(a), self.operand(b));
                let helper = match op {
                    BinOp::Add => "ferro_add",
                    BinOp::Sub => "ferro_sub",
                    BinOp::Mul => "ferro_mul",
                    BinOp::Div => "ferro_div",
                    BinOp::Rem => "ferro_rem",
                    BinOp::Shl => "ferro_shl",
                    BinOp::Shr => "ferro_shr",
                    BinOp::And | BinOp::Or => {
                        unreachable!("short-circuit ops are lowered to branches")
                    }
                    _ => return format!("({a} {} {b})", op.as_str()),
                };
                format!("{helper}({a}, {b}, {})", self.loc(span))
            }
        }
    }

    fn statement(&mut self, s: &Statement) {
        let StatementKind::Assign(place, rv) = &s.kind;
        let rhs = self.rvalue(rv, s.span);
        let _ = writeln!(self.out, "    _{} = {rhs};", place.local.0);
    }

    fn terminator(&mut self, t: &Terminator) {
        match t {
            Terminator::Goto(bb) => {
                let _ = writeln!(self.out, "    goto bb{};", bb.0);
            }
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                let _ = writeln!(
                    self.out,
                    "    if ({}) goto bb{}; else goto bb{};",
                    self.operand(cond),
                    then_bb.0,
                    else_bb.0
                );
            }
            Terminator::Return => {
                let _ = writeln!(self.out, "    return _0;");
            }
            Terminator::Unreachable => {
                let _ = writeln!(
                    self.out,
                    "    ferro_panic(\"entered unreachable code\", {});",
                    c_string(&self.f.name)
                );
            }
            Terminator::Call {
                callee,
                args,
                dest,
                target,
                span,
            } => {
                match callee {
                    Callee::Fn(i) => {
                        let args: Vec<String> = args.iter().map(|a| self.operand(a)).collect();
                        let _ = writeln!(
                            self.out,
                            "    _{} = f_{}({});",
                            dest.local.0,
                            self.m.fns[*i].name,
                            args.join(", ")
                        );
                    }
                    Callee::Print {
                        pieces,
                        newline,
                        stderr,
                    } => {
                        let stream = if *stderr { "stderr" } else { "stdout" };
                        let mut args = args.iter();
                        for piece in pieces {
                            let line = match piece {
                                FmtPiece::Lit(s) => {
                                    format!(
                                        "ferro_write_str({stream}, {}, {});",
                                        c_string(s),
                                        s.len()
                                    )
                                }
                                FmtPiece::Arg => {
                                    let a = args.next().expect("placeholder count checked by sema");
                                    let writer = match self.f.operand_ty(a) {
                                        Ty::Bool => "ferro_write_bool",
                                        _ => "ferro_write_i64",
                                    };
                                    format!("{writer}({stream}, {});", self.operand(a))
                                }
                            };
                            let _ = writeln!(self.out, "    {line}");
                        }
                        if *newline {
                            let _ = writeln!(self.out, "    ferro_write_newline({stream});");
                        }
                        let _ = writeln!(self.out, "    _{} = 0;", dest.local.0);
                    }
                    Callee::Panic { message } => {
                        let _ = writeln!(
                            self.out,
                            "    ferro_panic({}, {});",
                            c_string(message),
                            self.loc(*span)
                        );
                    }
                }
                if let Some(t) = target {
                    let _ = writeln!(self.out, "    goto bb{};", t.0);
                }
            }
        }
    }
}
```

- [ ] **Step 4: Run the tests and confirm they pass**

Run: `cargo test -p ferro_codegen_c && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: `test result: ok. 1 passed`. The generated C is exercised end to end in Tasks 7 and 8., with no clippy warnings and no formatting changes.

- [ ] **Step 5: Check that the runtime compiles on its own**

Run: `cc -std=c11 -Wall -Wextra -c crates/ferro_runtime/c/ferro_rt.c -o /dev/null`
Expected: no output and exit code 0.

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/ferro_codegen_c crates/ferro_runtime
git commit -m "feat(codegen): portable C runtime and FIR-to-C11 backend"
```

---

### Task 7: Driver library and `ferro` CLI

Connects the stages together, tracks the current stage so internal compiler errors can name it, times each stage for `--timings`, invokes the C compiler, and implements `run`/`build`/`check`.

**Files:**
- Create: `crates/ferro_driver/Cargo.toml`
- Create: `crates/ferro_driver/src/lib.rs`
- Create: `crates/ferro_driver/src/main.rs`

**Interfaces:**
- Consumes: every earlier task
- Produces:
  - `Timings { entries }` and `Timings::report() -> String`
  - `current_stage() -> &'static str`
  - `Frontend { module, interner, tables }` and `check(&SourceFile, &mut Timings) -> Result<Frontend, Vec<Diagnostic>>`
  - `compile_to_c(&SourceFile, release: bool, &mut Timings) -> Result<String, Vec<Diagnostic>>`
  - `render_diagnostics(&[Diagnostic], &SourceFile) -> String`
  - `BuildOptions { release, sanitize, cc: Option<String> }` and `BuildError::{Compile(Vec<Diagnostic>), Io(String), CcFailed(String)}`
  - `build_executable(&SourceFile, out: &Path, &BuildOptions, &mut Timings) -> Result<(), BuildError>`
  - `temp_dir(prefix) -> io::Result<PathBuf>`
  - Binary `ferro`. Exit codes: 0 on success, 1 for compile errors, 2 for bad usage, 101 for an internal compiler error; `run` passes through the program's own exit code.

- [ ] **Step 1: Write `crates/ferro_driver/Cargo.toml`**

```toml
[package]
name = "ferro_driver"
version.workspace = true
edition.workspace = true
license.workspace = true

[[bin]]
name = "ferro"
path = "src/main.rs"

[dependencies]
ferro_diag.workspace = true
ferro_syntax.workspace = true
ferro_sema.workspace = true
ferro_fir.workspace = true
ferro_codegen_c.workspace = true
ferro_runtime.workspace = true
```

- [ ] **Step 2: Write `crates/ferro_driver/src/lib.rs`**

```rust
//! The compiler pipeline as a library: used by the `ferro` binary and by the
//! integration test harness.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ferro_codegen_c::CodegenOptions;
use ferro_diag::{Diagnostic, Diagnostics, SourceFile};
use ferro_sema::Tables;
use ferro_syntax::Interner;
use ferro_syntax::ast::Module;

thread_local! {
    static STAGE: Cell<&'static str> = const { Cell::new("startup") };
}

/// The pipeline stage currently running on this thread (for ICE reports).
pub fn current_stage() -> &'static str {
    STAGE.with(|s| s.get())
}

/// Wall-clock time per stage, printed by `--timings`.
#[derive(Debug, Default)]
pub struct Timings {
    pub entries: Vec<(&'static str, Duration)>,
}

impl Timings {
    pub fn report(&self) -> String {
        let mut out = String::new();
        for (name, d) in &self.entries {
            out.push_str(&format!(
                "{name:>10}  {:>9.3} ms\n",
                d.as_secs_f64() * 1000.0
            ));
        }
        let total: Duration = self.entries.iter().map(|(_, d)| *d).sum();
        out.push_str(&format!(
            "{:>10}  {:>9.3} ms\n",
            "total",
            total.as_secs_f64() * 1000.0
        ));
        out
    }
}

fn stage<T>(name: &'static str, timings: &mut Timings, f: impl FnOnce() -> T) -> T {
    STAGE.with(|s| s.set(name));
    let start = Instant::now();
    let result = f();
    timings.entries.push((name, start.elapsed()));
    result
}

pub struct Frontend {
    pub module: Module,
    pub interner: Interner,
    pub tables: Tables,
}

/// Parse and type-check. Returns all diagnostics if any error was reported.
pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<Diagnostic>> {
    let mut diags = Diagnostics::new();
    let mut interner = Interner::new();
    let module = stage("parse", timings, || {
        ferro_syntax::parse(file, &mut interner, &mut diags)
    });
    let tables = stage("typecheck", timings, || {
        ferro_sema::check(&module, &interner, &mut diags)
    });
    if diags.has_errors() {
        return Err(diags.into_vec());
    }
    Ok(Frontend {
        module,
        interner,
        tables,
    })
}

/// Run the whole pipeline up to C source.
pub fn compile_to_c(
    file: &SourceFile,
    release: bool,
    timings: &mut Timings,
) -> Result<String, Vec<Diagnostic>> {
    let fe = check(file, timings)?;
    let fir = stage("lower", timings, || {
        ferro_fir::lower_module(&fe.module, &fe.tables, &fe.interner)
    });
    let c = stage("codegen", timings, || {
        ferro_codegen_c::generate(&fir, file, &CodegenOptions { checked: !release })
    });
    Ok(c)
}

pub fn render_diagnostics(diags: &[Diagnostic], file: &SourceFile) -> String {
    diags
        .iter()
        .map(|d| ferro_diag::render(d, file))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Default, Clone)]
pub struct BuildOptions {
    pub release: bool,
    /// Build with AddressSanitizer and UBSan (used by the test harness).
    pub sanitize: bool,
    /// C compiler to use; defaults to `$CC`, then `tcc` (debug only), then `cc`.
    pub cc: Option<String>,
}

#[derive(Debug)]
pub enum BuildError {
    /// The program has errors; render them with `render_diagnostics`.
    Compile(Vec<Diagnostic>),
    /// The C compiler could not be started or the build directory failed.
    Io(String),
    /// The C compiler rejected our output: a compiler bug.
    CcFailed(String),
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}

fn pick_cc(opts: &BuildOptions) -> String {
    if let Some(cc) = &opts.cc {
        return cc.clone();
    }
    if let Ok(cc) = std::env::var("CC") {
        return cc;
    }
    if !opts.release && !opts.sanitize && on_path("tcc") {
        return "tcc".to_string();
    }
    "cc".to_string()
}

/// A fresh, empty temporary directory, unique per process and call.
pub fn temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Compile `file` to a native executable at `out`.
pub fn build_executable(
    file: &SourceFile,
    out: &Path,
    opts: &BuildOptions,
    timings: &mut Timings,
) -> Result<(), BuildError> {
    let c = compile_to_c(file, opts.release, timings).map_err(BuildError::Compile)?;
    let io = |e: std::io::Error| BuildError::Io(e.to_string());
    let dir = temp_dir("ferro-build").map_err(io)?;
    let c_path = dir.join("main.c");
    std::fs::write(&c_path, c).map_err(io)?;
    std::fs::write(dir.join(ferro_runtime::HEADER_NAME), ferro_runtime::HEADER).map_err(io)?;
    std::fs::write(dir.join(ferro_runtime::SOURCE_NAME), ferro_runtime::SOURCE).map_err(io)?;

    let cc = pick_cc(opts);
    let mut cmd = Command::new(&cc);
    cmd.arg("-std=c11");
    if opts.sanitize {
        cmd.args([
            "-O1",
            "-g",
            "-fsanitize=address,undefined",
            "-fno-omit-frame-pointer",
            "-fno-sanitize-recover=all",
        ]);
    } else if opts.release {
        cmd.arg("-O2");
    } else {
        cmd.args(["-O0", "-g"]);
    }
    cmd.arg("-o")
        .arg(out)
        .arg(&c_path)
        .arg(dir.join(ferro_runtime::SOURCE_NAME));
    let result = stage("cc", timings, || cmd.output());
    let _ = std::fs::remove_dir_all(&dir);
    let output =
        result.map_err(|e| BuildError::Io(format!("could not run C compiler `{cc}`: {e}")))?;
    if !output.status.success() {
        return Err(BuildError::CcFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(())
}
```

- [ ] **Step 3: Write `crates/ferro_driver/src/main.rs`**

```rust
//! `ferro` command-line interface.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use ferro_diag::SourceFile;
use ferro_driver::{BuildError, BuildOptions, Timings};

const USAGE: &str = "\
usage: ferro <command> <file.fe> [options]

commands:
  run      compile and run the program
  build    compile to an executable
  check    report errors without compiling

options:
  --release      optimize (-O2) and wrap on integer overflow
  --emit=c       also write the generated C to <name>.c
  --timings      print time spent in each compiler stage
  --cc=<path>    C compiler to use (default: $CC, tcc, cc)
  -o <path>      output path for `build` (default: <name>)
";

struct Args {
    command: String,
    file: PathBuf,
    release: bool,
    emit_c: bool,
    timings: bool,
    cc: Option<String>,
    out: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or("missing command")?;
    if !matches!(command.as_str(), "run" | "build" | "check") {
        return Err(format!("unknown command `{command}`"));
    }
    let mut args = Args {
        command,
        file: PathBuf::new(),
        release: false,
        emit_c: false,
        timings: false,
        cc: None,
        out: None,
    };
    let mut file = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--release" => args.release = true,
            "--emit=c" => args.emit_c = true,
            "--timings" => args.timings = true,
            "-o" => args.out = Some(it.next().ok_or("`-o` needs a path")?.into()),
            _ if a.starts_with("--cc=") => args.cc = Some(a["--cc=".len()..].to_string()),
            _ if a.starts_with('-') => return Err(format!("unknown option `{a}`")),
            _ if file.is_none() => file = Some(PathBuf::from(a)),
            _ => return Err(format!("unexpected argument `{a}`")),
        }
    }
    args.file = file.ok_or("missing input file")?;
    Ok(args)
}

fn install_ice_hook() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!(
            "internal compiler error in {}: {info}",
            ferro_driver::current_stage()
        );
        eprintln!("note: this is a bug in ferro; please report it with the input program");
        std::process::exit(101);
    }));
}

fn main() -> ExitCode {
    install_ice_hook();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let text = match std::fs::read_to_string(&args.file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read `{}`: {e}", args.file.display());
            return ExitCode::from(1);
        }
    };
    let name = args
        .file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = SourceFile::new(name, text);
    let stem = args
        .file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or("out".into());
    let mut timings = Timings::default();
    let code = run(&args, &file, &stem, &mut timings);
    if args.timings {
        eprint!("{}", timings.report());
    }
    code
}

fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> ExitCode {
    if args.command == "check" {
        return match ferro_driver::check(file, timings) {
            Ok(_) => ExitCode::SUCCESS,
            Err(diags) => report(&diags, file),
        };
    }
    if args.emit_c {
        match ferro_driver::compile_to_c(file, args.release, &mut Timings::default()) {
            Ok(c) => {
                if let Err(e) = std::fs::write(format!("{stem}.c"), c) {
                    eprintln!("error: cannot write `{stem}.c`: {e}");
                    return ExitCode::from(1);
                }
            }
            Err(diags) => return report(&diags, file),
        }
    }
    let opts = BuildOptions {
        release: args.release,
        sanitize: false,
        cc: args.cc.clone(),
    };
    let (out, temp) = match (&args.command[..], &args.out) {
        ("build", Some(o)) => (o.clone(), None),
        ("build", None) => (PathBuf::from(stem), None),
        _ => match ferro_driver::temp_dir("ferro-run") {
            Ok(dir) => (dir.join(stem), Some(dir)),
            Err(e) => {
                eprintln!("error: cannot create temporary directory: {e}");
                return ExitCode::from(1);
            }
        },
    };
    let code = match ferro_driver::build_executable(file, &out, &opts, timings) {
        Ok(()) if args.command == "run" => execute(&out),
        Ok(()) => ExitCode::SUCCESS,
        Err(BuildError::Compile(diags)) => report(&diags, file),
        Err(BuildError::Io(e)) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
        Err(BuildError::CcFailed(stderr)) => {
            eprintln!("internal compiler error in cc: the generated C failed to compile\n{stderr}");
            ExitCode::from(101)
        }
    };
    if let Some(dir) = temp {
        let _ = std::fs::remove_dir_all(dir);
    }
    code
}

fn report(diags: &[ferro_diag::Diagnostic], file: &SourceFile) -> ExitCode {
    eprint!("{}", ferro_driver::render_diagnostics(diags, file));
    let n = diags
        .iter()
        .filter(|d| d.severity == ferro_diag::Severity::Error)
        .count();
    eprintln!(
        "\nerror: could not compile `{}` due to {n} previous error(s)",
        file.name
    );
    ExitCode::from(1)
}

fn execute(program: &Path) -> ExitCode {
    match Command::new(program).status() {
        Ok(status) => match status.code() {
            Some(c) => ExitCode::from(c as u8),
            None => {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(sig) = status.signal() {
                        return ExitCode::from(128u8.wrapping_add(sig as u8));
                    }
                }
                ExitCode::from(1)
            }
        },
        Err(e) => {
            eprintln!("error: cannot run `{}`: {e}", program.display());
            ExitCode::from(1)
        }
    }
}
```

- [ ] **Step 4: Smoke-test the CLI end to end**

Create `/tmp/fib.fe`:

```ferro
fn fib(n: int) -> int {
    if n < 2 { return n }
    fib(n - 1) + fib(n - 2)
}

fn main() {
    var i = 0
    while i < 10 {
        print("{} ", fib(i))
        i += 1
    }
    println("")
    let big = loop { break 1 << 62 }
    println("big={} neg={} not={} {}", big, -big, !0, true && !false)
}
```

Run: `cargo run -q -p ferro_driver -- run /tmp/fib.fe --timings`
Expected stdout:

```
0 1 1 2 3 5 8 13 21 34 
big=4611686018427387904 neg=-4611686018427387904 not=-1 true
```

Expected stderr: a timing table with rows `parse`, `typecheck`, `lower`, `codegen`, `cc` and `total`.

Also run each of these and check the result:
- `printf 'fn main() { x }\n' > /tmp/bad.fe && cargo run -q -p ferro_driver -- check /tmp/bad.fe; echo $?` should print an `error[E0201]: cannot find value `x` in this scope` block and then `1`.
- `cargo run -q -p ferro_driver -- build /tmp/fib.fe --release -o /tmp/fib && /tmp/fib` should print the same output as above.
- `cargo run -q -p ferro_driver -- build /tmp/fib.fe --emit=c -o /tmp/fib && head -3 fib.c` should show the line `/* Generated by ferro. Do not edit. */`. Delete `fib.c` afterwards.
- `cargo run -q -p ferro_driver -- frobnicate x.fe; echo $?` should print usage and then `2`.

- [ ] **Step 5: Lint**

Run: `cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: no warnings and no formatting changes.

- [ ] **Step 6: Commit**

```bash
git add Cargo.lock crates/ferro_driver
git commit -m "feat(driver): pipeline library and ferro run/build/check CLI"
```

---

### Task 8: Integration test harness and test corpus

A data-driven harness: each `.fe` file in `tests/run` must compile, run and print its `// expect:` block, both in a normal build and under ASan+UBSan. Each `.fe` file in `tests/fail` must produce exactly its `// error:` annotations.

**Files:**
- Create: `crates/ferro_tests/Cargo.toml`
- Create: `crates/ferro_tests/src/lib.rs`
- Create: `crates/ferro_tests/tests/harness.rs`
- Create: `tests/run/*.fe` (11 programs) and `tests/fail/*.fe` (11 programs), listed in full below

**Interfaces:**
- Consumes: Task 7: `check`, `build_executable`, `BuildOptions`, `BuildError`, `Timings`, `render_diagnostics`, `temp_dir`. Task 1: `SourceFile`, `Diagnostic::primary_span`.
- Produces:
  - the `cargo test -p ferro_tests` test suite (`run_tests`, `run_tests_sanitized`, `fail_tests`)

- [ ] **Step 1: Write `crates/ferro_tests/Cargo.toml`**

```toml
[package]
name = "ferro_tests"
version.workspace = true
edition.workspace = true
license.workspace = true
publish = false

[dependencies]

[dev-dependencies]
ferro_diag.workspace = true
ferro_driver.workspace = true
```

- [ ] **Step 2: Write `crates/ferro_tests/src/lib.rs`**

```rust
//! Test-only crate: see tests/harness.rs.
```

- [ ] **Step 3: Write `crates/ferro_tests/tests/harness.rs`**

```rust
//! Runs every program in `tests/run` and `tests/fail` (repo root).
//!
//! `tests/run/*.fe`: compiled and executed. Expected stdout is given by a
//! comment block at the end of the file:
//!
//! ```text
//! // expect:
//! // line one
//! // line two
//! // expect-exit: 101      (optional, default 0)
//! ```
//!
//! `tests/fail/*.fe`: must fail to compile with exactly the listed errors:
//! `// error: E0201 @ 3` means error code E0201 with its primary label on line 3.

use std::path::{Path, PathBuf};
use std::process::Command;

use ferro_diag::SourceFile;
use ferro_driver::{BuildError, BuildOptions, Timings};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn fe_files(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "fe"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .fe files in {dir}");
    files
}

fn load(path: &Path) -> SourceFile {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    SourceFile::new(name, std::fs::read_to_string(path).unwrap())
}

struct Expect {
    stdout: String,
    exit: i32,
}

fn parse_expect(src: &str) -> Expect {
    let mut stdout = String::new();
    let mut exit = 0;
    let mut in_block = false;
    for line in src.lines() {
        let line = line.trim();
        if let Some(code) = line.strip_prefix("// expect-exit:") {
            exit = code.trim().parse().expect("bad expect-exit");
        } else if line == "// expect:" {
            in_block = true;
        } else if in_block {
            match line.strip_prefix("//") {
                Some(rest) => {
                    stdout.push_str(rest.strip_prefix(' ').unwrap_or(rest));
                    stdout.push('\n');
                }
                None => in_block = false,
            }
        }
    }
    Expect { stdout, exit }
}

fn parse_errors(src: &str) -> Vec<(String, usize)> {
    let mut errors: Vec<(String, usize)> = src
        .lines()
        .filter_map(|l| l.split_once("// error:").map(|(_, rest)| rest))
        .map(|rest| {
            let (code, line) = rest
                .split_once('@')
                .expect("expected `// error: CODE @ LINE`");
            (
                code.trim().to_string(),
                line.trim().parse().expect("bad line number"),
            )
        })
        .collect();
    errors.sort();
    errors
}

fn run_all(sanitize: bool) {
    let mut failures = vec![];
    let out_dir = ferro_driver::temp_dir("ferro-tests").unwrap();
    for path in fe_files("tests/run") {
        let file = load(&path);
        let expect = parse_expect(&file.text);
        let exe = out_dir.join(path.file_stem().unwrap());
        let opts = BuildOptions {
            sanitize,
            ..BuildOptions::default()
        };
        match ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
            Ok(()) => {}
            Err(BuildError::Compile(d)) => {
                failures.push(format!(
                    "{}: failed to compile:\n{}",
                    file.name,
                    ferro_driver::render_diagnostics(&d, &file)
                ));
                continue;
            }
            Err(e) => {
                failures.push(format!("{}: build error: {e:?}", file.name));
                continue;
            }
        }
        let output = Command::new(&exe).output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let code = output.status.code().unwrap_or(-1);
        if stdout != expect.stdout || code != expect.exit {
            failures.push(format!(
                "{}: expected exit {} and stdout:\n{}\ngot exit {code} and stdout:\n{stdout}\nstderr:\n{}",
                file.name,
                expect.exit,
                expect.stdout,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&out_dir);
    assert!(
        failures.is_empty(),
        "{} run test(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn run_tests() {
    run_all(false);
}

#[test]
fn run_tests_sanitized() {
    run_all(true);
}

#[test]
fn fail_tests() {
    let mut failures = vec![];
    for path in fe_files("tests/fail") {
        let file = load(&path);
        let expected = parse_errors(&file.text);
        assert!(
            !expected.is_empty(),
            "{}: no `// error:` annotations",
            file.name
        );
        let diags = match ferro_driver::check(&file, &mut Timings::default()) {
            Ok(_) => {
                failures.push(format!(
                    "{}: compiled successfully but errors were expected",
                    file.name
                ));
                continue;
            }
            Err(d) => d,
        };
        let mut got: Vec<(String, usize)> = diags
            .iter()
            .map(|d| {
                let line = d.primary_span().map(|s| file.line_col(s.lo).0).unwrap_or(0);
                (d.code.to_string(), line)
            })
            .collect();
        got.sort();
        if got != expected {
            failures.push(format!(
                "{}: expected {expected:?}, got {got:?}\n{}",
                file.name,
                ferro_driver::render_diagnostics(&diags, &file)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} fail test(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
```

- [ ] **Step 4: Write the run tests (`tests/run/`)**

`tests/run/arithmetic.fe`:

```ferro
fn main() {
    println("{}", 1 + 2 * 3)
    println("{}", (1 + 2) * 3)
    println("{}", 10 - 4 - 3)
    println("{} {}", 7 / 2, -7 / 2)
    println("{} {}", 7 % 3, -7 % 3)
    println("{} {} {}", 6 & 3, 6 | 3, 6 ^ 3)
    println("{} {}", 1 << 10, -16 >> 2)
    println("{} {}", -(5), !0)
    println("{} {}", 9223372036854775807, -9223372036854775807 - 1)
    println("{} {} {}", 3 < 4, 3 >= 4, 2 == 2)
}

// expect:
// 7
// 9
// 3
// 3 -3
// 1 -1
// 2 7 5
// 1024 -4
// -5 -1
// 9223372036854775807 -9223372036854775808
// true false true
```

`tests/run/control_flow.fe`:

```ferro
fn classify(n: int) -> int {
    if n < 0 {
        -1
    } else if n == 0 {
        0
    } else {
        1
    }
}

fn main() {
    println("{} {} {}", classify(-5), classify(0), classify(9))

    var sum = 0
    var i = 0
    while i < 10 {
        i += 1
        if i % 2 == 0 { continue }
        if i > 7 { break }
        sum += i
    }
    println("sum={}", sum)

    var n = 0
    let found = loop {
        n += 1
        if n * n > 50 { break n }
    }
    println("found={}", found)

    let x = {
        let a = 2
        a * 21
    }
    println("x={}", x)
}

// expect:
// -1 0 1
// sum=16
// found=8
// x=42
```

`tests/run/divide_by_zero.fe`:

```ferro
fn div(a: int, b: int) -> int {
    a / b
}

fn main() {
    println("{}", div(10, 2))
    println("{}", div(1, 0))
}

// expect:
// 5
// expect-exit: 101
```

`tests/run/evaluation_order.fe`:

```ferro
fn main() {
    var x = 1
    let y = x + { x = 10; x }
    println("{} {}", x, y)
}

// expect:
// 10 11
```

`tests/run/explicit_panic.fe`:

```ferro
fn check(n: int) -> int {
    if n > 2 {
        panic("too big")
    }
    n
}

fn main() {
    println("{}", check(1))
    println("{}", check(3))
}

// expect:
// 1
// expect-exit: 101
```

`tests/run/fizzbuzz.fe`:

```ferro
fn main() {
    var i = 1
    while i <= 15 {
        if i % 15 == 0 {
            println("FizzBuzz")
        } else if i % 3 == 0 {
            println("Fizz")
        } else if i % 5 == 0 {
            println("Buzz")
        } else {
            println("{}", i)
        }
        i += 1
    }
}

// expect:
// 1
// 2
// Fizz
// 4
// Buzz
// Fizz
// 7
// 8
// Fizz
// Buzz
// 11
// Fizz
// 13
// 14
// FizzBuzz
```

`tests/run/format.fe`:

```ferro
fn main() {
    println("{{}} {} {:?} {}", 1, true, false)
    eprintln("this goes to stderr")
}

// expect:
// {} 1 true false
```

`tests/run/functions.fe`:

```ferro
fn fact(n: int) -> int {
    if n <= 1 { return 1 }
    n * fact(n - 1)
}

fn is_even(n: int) -> bool {
    if n == 0 { true } else { is_odd(n - 1) }
}

fn is_odd(n: int) -> bool {
    if n == 0 { false } else { is_even(n - 1) }
}

fn shout(n: int) {
    println("n is {}", n)
}

fn main() {
    println("{}", fact(20))
    println("{} {}", is_even(10), is_odd(7))
    shout(3)
}

// expect:
// 2432902008176640000
// true true
// n is 3
```

`tests/run/hello.fe`:

```ferro
fn main() {
    println("hello, ferro")
    print("no newline")
    println("")
}

// expect:
// hello, ferro
// no newline
```

`tests/run/overflow_panics.fe`:

```ferro
fn main() {
    var x = 9223372036854775807
    println("before")
    x += 1
    println("unreachable {}", x)
}

// expect:
// before
// expect-exit: 101
```

`tests/run/short_circuit.fe`:

```ferro
fn t(n: int) -> bool {
    println("t{}", n)
    true
}

fn f(n: int) -> bool {
    println("f{}", n)
    false
}

fn main() {
    println("{}", f(1) && t(2))
    println("{}", t(3) || f(4))
    println("{}", t(5) && f(6) || t(7))
}

// expect:
// f1
// false
// t3
// true
// t5
// f6
// t7
// true
```

- [ ] **Step 5: Write the fail tests (`tests/fail/`)**

`tests/fail/arity.fe`:

```ferro
fn two(a: int, b: int) -> int { a + b }

fn main() {
    let x = two(1) // error: E0203 @ 4
}
```

`tests/fail/duplicate_fn.fe`:

```ferro
fn f() {}
fn f() {} // error: E0212 @ 2

fn main() {}
```

`tests/fail/format_errors.fe`:

```ferro
fn main() {
    println("{} {}", 1)  // error: E0217 @ 2
    println(5)           // error: E0215 @ 3
    println("{")         // error: E0216 @ 4
}
```

`tests/fail/immutable.fe`:

```ferro
fn main() {
    let x = 1
    x = 2 // error: E0208 @ 3
    var y = 1
    y = 2
}
```

`tests/fail/lex_errors.fe`:

```ferro
fn main() {
    let a = 1 $      // error: E0001 @ 2
    let b = 0x       // error: E0006 @ 3
}
```

`tests/fail/loops.fe`:

```ferro
fn main() {
    break               // error: E0209 @ 2
    while true {
        break 5         // error: E0210 @ 4
    }
}
```

`tests/fail/no_main.fe`:

```ferro
// error: E0211 @ 0
fn helper() {}
```

`tests/fail/parse_errors.fe`:

```ferro
fn main() {
    let = 5          // error: E0101 @ 2
    let y = 1 +      // error: E0102 @ 4
}

fn other() {
    1 2              // error: E0101 @ 7
}
```

`tests/fail/type_mismatch.fe`:

```ferro
fn f(x: int) -> bool {
    x                       // error: E0202 @ 2
}

fn main() {
    let a: int = true       // error: E0202 @ 6
    if 1 { }                // error: E0202 @ 7
    let b = 1 + false       // error: E0202 @ 8
    let c = f(true)         // error: E0202 @ 9
}
```

`tests/fail/undefined_name.fe`:

```ferro
fn main() {
    let a = 1
    println("{}", b) // error: E0201 @ 3
    missing(a)       // error: E0201 @ 4
}
```

`tests/fail/unknown_type.fe`:

```ferro
fn f(x: Text) {} // error: E0204 @ 1

fn main() {}
```

- [ ] **Step 6: Run the whole suite**

Run: `cargo test --workspace`
Expected: every crate reports `ok`, and `ferro_tests` reports `test result: ok. 3 passed`. The sanitizer pass compiles 11 programs with ASan and can take about a minute on slow machines.

If `run_tests_sanitized` fails because the sanitizer runtime libraries are missing (e.g. `cannot find -lasan`), install them (`sudo apt install libasan8 libubsan1` on Ubuntu, or use `CC=clang`). Do not skip the test.

- [ ] **Step 7: Prove the harness catches regressions**

Temporarily change `// 7` to `// 8` in the first line of the `// expect:` block of `tests/run/arithmetic.fe` and run `cargo test -p ferro_tests run_tests`. Expected: FAIL, reporting `arithmetic.fe: expected exit 0 and stdout: 8 ...`. Revert the change and run it again. Expected: PASS.

- [ ] **Step 8: Lint**

Run: `cargo clippy --workspace --all-targets && cargo fmt --all -- --check`
Expected: no warnings and no formatting changes.

- [ ] **Step 9: Commit**

```bash
git add Cargo.lock crates/ferro_tests tests
git commit -m "test: data-driven run/fail harness with sanitizer pass and initial corpus"
```

---

## Done criteria for Plan 1

- [ ] `cargo test --workspace` passes, including all three harness tests (normal run, sanitizer run, fail tests).
- [ ] `cargo clippy --workspace --all-targets` and `cargo fmt --all -- --check` are clean.
- [ ] `ferro run tests/run/fizzbuzz.fe` prints FizzBuzz from 1 to 15.
- [ ] `ferro check --timings tests/run/control_flow.fe` reports a total under 50 ms.

**Next:** Plan 2 (structs, enums, `match`, tuples, methods, integer widths, `f64`, `char`). It extends `Place` with projections, `Ty` with ADTs, and adds E04xx pattern diagnostics.
