# Ferro Plan 5: Coloured Diagnostics, Precise Locations, `#line`, Examples and the Benchmark Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Finish v0.1. Colour diagnostics the way rustc does, behind `--color=auto|always|never` and `NO_COLOR`. Make E0301 point at the operand that is used, not the statement around it, and pin that with column-precise fail tests. Add hints for the mechanical fixes of spec §4: borrow it, convert it, write a float literal, a similar name exists, call the method. Close the audit's driver gaps: no more overwriting the source file, environment errors reported as errors rather than internal compiler errors, and deep expressions that no longer overflow the compiler's stack. Emit `#line` directives so `gdb` and sanitizer reports show `.fe` lines. Move the spec's programs into `examples/`, where the harness runs them. Add the compile-speed benchmark in `bench/`, and check off the definition of done of spec §6.

**Architecture:** No language feature changes, and the pipeline is the same as in Plan 4: parse → sema (types, then `own.rs`) → lower → borrowck (E0301) → drop elaboration → validate (debug builds) → C. The changes sit at its edges.
- **Colour.** `ferro_diag::render` and the new `render_color` both call one private `render_with(d, file, &Palette)`. The plain palette's strings are all empty, so the plain output can't drift from the coloured one, and every existing test keeps passing untouched.
- **Locations.** The borrow checker blames the span of the FIR statement or call that uses a local. So lowering now reads an operand in a movable local into a temporary with the operand's own span (`spanned_operand`), or borrows it into a `&T` temporary for `print` and string operators. Sema gets a `hints.rs` with a Levenshtein helper and the hint builders.
- **Driver.** `ferro_driver::check` runs on a scoped thread with a 256 MiB stack. `main.rs` checks the `.fe` extension and that `-o` isn't the input. `build_executable` checks the output path before running the C compiler.
- **`#line`.** `SourceFile` gains a `path`. Codegen records a mark (C offset → `.fe` line) per statement and call, then `pin_lines` adds `#line` wherever the C compiler's own count would name the wrong `.fe` line. A `LineMap` resets the mapping to `<stem>.c` around all generated-only code.
- **Examples and bench.** These are a harness change (`run_files()` adds `examples/*.fe` to every run pass) and two Python 3 scripts.

**Tech Stack:** Rust 2024 edition, no third-party crates, C11 (`cc`; `tcc` for debug builds when it is on `PATH`), linked with `-lm`. Python 3, standard library only, for `bench/`.

**Where this fits:** Plan 5 is the last of the five plans for the v0.1 spec (`docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md`). It covers:
- what is left of §3: `ferro_diag` colour, and `#line` in `ferro_codegen_c`;
- §4: labels on the use itself, and hints for mechanical fixes;
- §5.5: the compile-speed benchmark;
- §6: the definition of done, meaning the `examples/` programs and the 50 ms `ferro check` budget.

It also fixes the gaps a spec audit found in the driver. After it, `docs/language/README.md` marks every v0.1 row as implemented and lists the three parts of the spec that v0.1 leaves undone.

## Global Constraints

- **Plans 1–4 still hold.** Everything in their Global Constraints applies:
  - the crate layout and `.fe` files;
  - error code ranges, and `W` codes for warnings;
  - the panic format: `panic at file:line:col: ...`, `_Exit(101)`, nothing dropped;
  - overflow semantics, and `{:?}` matching Rust's `Debug`;
  - no third-party crates;
  - clippy and fmt clean at every commit;
  - generated C that compiles with `-std=c11 -pedantic-errors` and runs cleanly under `-fsanitize=address,undefined`;
  - E0301 coming only from `ferro_borrowck`;
  - documentation landing with each feature;
  - the harness rules: `// expect:`, `// expect-exit:`, `// expect-stderr:` and `// stdin:` annotations; programs run from the repository root; run programs compile without warnings.

  No new error codes are added. Existing codes gain hints.
- **`--color=auto|always|never`.**
  - The default is `auto`. It colours only when stderr is a terminal (`std::io::IsTerminal`) and `NO_COLOR` is unset or empty.
  - `always` colours even when `NO_COLOR` is set. `never` never colours.
  - Any other value is a usage error (exit 2): ``unknown `--color` value `x` (expected auto, always or never)``.
  - Colour applies only to diagnostics and to the `error` of the summary line `error: could not compile ...`. Usage, cannot-read, ICE and `--timings` output, and the warning summary line, stay plain.
  - The SGR codes follow rustc:
    - `\x1b[1;31m` for errors;
    - `\x1b[1;33m` for warnings;
    - `\x1b[1m` for the message, `note` and `hint`;
    - `\x1b[1;34m` for `-->`, the gutter, line numbers, `=` and secondary labels.

    Every styled span ends with `\x1b[0m`.
  - `render` stays byte-for-byte what it was.
- **The source file is never overwritten.**
  - The input must end in `.fe`. Otherwise it is a usage error (exit 2): ``error: `prog.txt` is not a Ferro source file (expected a `.fe` extension)``.
  - `build -o X` where `X` canonicalizes to the input is ``error: the output path `X` is the input file`` with exit 1.
- **Exit codes.**
  - 0: success.
  - 1: compile errors, or an environment problem:
    - a file that can't be read;
    - ``cannot write `<path>`: <reason>`` for an output that is a directory or whose directory is missing or is a file;
    - ``could not run the C compiler `<cc>`: <reason>``.
  - 2: usage.
  - 101: a panic in a Ferro program, or an internal compiler error. A C compiler that runs but rejects the generated C stays an ICE (exit 101). Its message names the compiler, says "(the C compiler printed nothing)" when stderr was empty, and adds a note that an unusual `--cc`/`$CC` may be the cause.
- **The compiler stack is 256 MiB, in the driver library.** `ferro_driver::check` (parse, typecheck, lower, borrowck, drops) runs on a scoped thread with `COMPILER_STACK_SIZE` = 256 MiB, so the harness's 2 MiB worker threads get it too. A panic is resumed on the caller. The ICE hook still reports the stage and exits 101.
- **`#line` mapping rules.**
  - Each C line of a function body, from the first FIR statement or call with a non-default span on, is pinned to the `.fe` line of the statement or call it was generated for. A directive is emitted whenever the C compiler's running count would give the wrong line, which in practice is about one per C line.
  - The function's closing `}` is pinned too.
  - Lines before the first mark keep their C numbers. That covers local declarations and `bb0:;`.
  - The path is `SourceFile.path` (the canonical absolute path, which `main.rs` sets) or, when unset, `SourceFile.name`. It is written with `c_string`.
  - All generated-only code maps to `<stem>.c` at its true line: `#line N "<stem>.c"` after the header, and after each function body. That code is types, glue, declarations and the C `main`.
  - The output stays ISO C11.
  - The C compiler runs with `current_dir` set to the build directory, on the file names `main.c` and `ferro_rt.c`, with an absolute `-o`. tcc puts the compiled file's directory in front of every `#line` path, even an absolute one.
- **Examples are run programs.**
  - Every `examples/*.fe` goes through the plain, tcc, sanitized and ISO C11 passes, by the same rules as `tests/run/*.fe`.
  - Each example must have an `// expect:` block and compile without warnings.
  - Examples run from the repository root.
  - An example and a run test must not share a file stem, because they share one output directory.
- **The benchmark needs only Python 3's standard library and never fails CI.**
  - `bench/gen.py` is deterministic (fixed seed).
  - `bench/run.py` records results in `bench/results.csv`. Only its 50 ms check of the examples gives it a non-zero exit status.
  - The harness test `bench_program_checks` skips with a message when `python3` is not on `PATH`, like the tcc pass.
  - `bench/out/` is gitignored.
- **Fail-test annotations take an optional column.** `// error: E0301 @ 8:19` pins the primary label's start to line 8, column 19 (1-based, counting chars). `@ 8` still means any column on line 8. Annotations with a column are matched first.
- **Docs:** there are no new chapters. Chapter 16 (the tool) and chapter 17 (errors) change in most tasks. New files: `examples/README.md` and `bench/README.md`. Task 5 adds the "v0.1 definition of done" section to `docs/language/README.md`.
- **Checks.** Each task ends with all tests green:
  - `cargo test --workspace` (run, sanitized, tcc if installed, and fail tests, plus the driver CLI tests);
  - `CC=clang cargo test -p ferro_tests`;
  - `cargo clippy --workspace --all-targets` with no warnings;
  - `cargo fmt --all -- --check`.

## Deviations from the spec

Each of these is deliberate.

- **Driver errors have no code.** Usage errors, an unreadable file, an unwritable output and a C compiler that can't start print `error: ...` without an `E` code. They are not diagnostics about a program. Spec §4 says every user-facing error has one.
- **No `insta` snapshot tests.** Spec §5.1 suggests them for the lexer and parser. Ferro uses no third-party crates, so those stages keep ordinary unit tests with expected values written out.
- **One type error skips all borrow checking.** The spec skips borrow checking only for the functions that failed to type-check. `driver::check` skips it for the whole program when any function has a type error, so ownership errors appear once the type errors are fixed. The guide already documents this.
- **The E0301 label covers the whole place.** The spec's example puts `^` under `c` in `println("{}", c.name)`. Ferro labels `c.name` (`^^^^^^`), starting at the same column, 8:19. Narrowing the label to the root would also move the span that index panics use.
- **About one `#line` per C line.** The design asked for a directive only when the `.fe` line changes. A `#line L` numbers the following C lines L+1, L+2, …, so that rule gave multi-line statements the wrong lines. `pin_lines` emits one wherever the count would be wrong instead. Generated C grows by roughly a third to a half; `json_tokenizer.fe` has 859 directives in 2743 C lines.
- **End-of-scope drops map to the `fn` line,** because drop elaboration gives them that span. Prologues (signatures, local declarations) map to `<stem>.c`. In a normal build, the reset names `<stem>.c` even though the file on disk is `main.c` in a deleted temp directory, so it matches the `--emit=c` output.
- **The sanitizer check uses ASan, not UBSan.** Safe Ferro panics before any undefined behaviour, so no UBSan report can be triggered. The driver test uses unbounded recursion, which gives `AddressSanitizer: stack-overflow`, and checks that the report names `deep.fe:2`. It skips when the report isn't symbolized, or when `$CC` is tcc.
- **The 256 MiB stack is in `ferro_driver`'s library, not `main.rs`,** so the harness gets it too. Nesting deep enough to exhaust 256 MiB still aborts with a stack overflow; there is no nesting-limit diagnostic.
- **Only three output problems are checked before cc:** a directory, a missing directory, and a parent that is a file. An output in a directory without write permission, or a read-only target, is still reported as a C compiler ICE.
- **Similar names are stricter than "distance ≤ 2".**
  - The name must be longer than 2 characters, and the distance must also be smaller than the candidate's length, so `std` doesn't suggest the local `s`.
  - Ties go to the alphabetically first candidate, so `printn` suggests `print`.
  - Hints for a non-place expression are generic: ``borrow it with `&` `` and ``convert it with `.as_i64()` ``. Sema has no source text, so it can only write out places.
- **Colour is only `--color` and `NO_COLOR`.** `CLICOLOR`, `CLICOLOR_FORCE` and `TERM=dumb` are not read. The `warning: ... generated N warning(s)` summary line stays plain.
- **`examples/wordfreq.fe` reads a file.**
  - It takes the path from the first line of standard input, or uses `examples/wordfreq.txt`.
  - On a `read_file` error it prints `error: <message>` to stderr and exits 0, since Ferro has no `exit`.
  - Its last expected line, `("THE", 5) 0`, and the two test-only statements behind it are gone. Those features are covered by `vectors.fe` and `vec_ownership.fe`.
- **`examples/shapes.fe` adds a three-line loop** that calls the spec program's otherwise unused `parse_size` on `"3"`, `"-2"` and `"big"`.
- **`bench/` details.**
  - Generated modules are about 130 lines, not 100.
  - The CSV's stage columns are `parse_ms` … `drops_ms`.
  - The recorded row's commit is `b9c6be7+dirty`. A commit can't name its own SHA, and the compiler measured is `main` after Plan 4.

## How to read the code in this plan

Each task shows **new files in full** and **changes to existing files as unified diffs** against the state the previous task left. The diffs are complete: every line to add or remove is shown, including the unit tests that live inside source files.
- **Applying a diff.** Save the block and run `git apply --3way <file>`, or edit by hand using the context lines. Run `cargo fmt` after applying.
- **Renames.** A rename is shown as a diff that `git apply` performs.
- **What counts as a test.** Every file under a `tests/` directory counts as a test file and appears in Step 1. That includes `crates/ferro_tests/tests/harness.rs` and `crates/ferro_driver/tests/*.rs`, as well as programs moved out of `tests/run/`.

## File Structure

```
crates/
  ferro_diag/src/     render.rs  Palette, render_color (render_with shared with render)
                      source.rs  SourceFile.path
                      lib.rs
  ferro_sema/src/     hints.rs   (new) edit_distance, similar_name, similar_name_hint, name candidates,
                                 unknown_field_hint, mismatch_hint, expr_text
                      check.rs   coerce_expr, mismatch, fits; unit tests for the hints
                      expr.rs    hints on E0201/E0204/E0224/E0225/E0234, &String interned for string operators
                      option.rs  string.rs  vec.rs  pat.rs  lib.rs  (similar-name hints)
  ferro_fir/src/      lower.rs   spanned_operand, in_movable_local; borrowed print and string operands
                      pretty.rs  (test expectations)
  ferro_borrowck/src/ check.rs   labels_point_at_the_operands; init.rs (doc); drops.rs (test expectations)
  ferro_codegen_c/    src/lib.rs LineMap, FnGen marks, mark_line, pin_lines; Cargo.toml (dev-dep ferro_syntax)
  ferro_driver/       src/lib.rs render_diagnostics_color, COMPILER_STACK_SIZE, on_compiler_stack,
                                 check_output_path, BuildError::CcFailed { cc, stderr }, cc run in the build dir
                      src/main.rs --color, ColorChoice, `.fe` check, is_same_file, ICE text, SourceFile.path
                      tests/cli.rs, tests/driver_errors.rs, tests/emit_c.rs (new)
  ferro_tests/tests/  harness.rs `@ LINE:COL`, run_files() with examples/, bench_program_checks, on_path
examples/             README.md, fizzbuzz.fe, shapes.fe, wordfreq.txt (new); bintree.fe, json_tokenizer.fe,
                      wordfreq.fe (moved from tests/run)
bench/                gen.py, run.py, results.csv, README.md (new); out/ (gitignored)
docs/language/        README.md (status rows, definition of done), 11, 12, 16, 17
tests/run, tests/fail move_locations.fe, hint_*.fe, deep_expressions.fe, wordfreq_missing_file.fe
README.md  .gitignore
```

---

### Task 1: Coloured diagnostics and `--color`

Adds the colour of spec §3's `ferro_diag`, following rustc's palette.

- **Renderer.** `render.rs` gets a private `Palette { error, warning, bold, accent, reset }` with two consts:
  - `PLAIN` has every field empty;
  - `COLOR` holds the SGR codes.

  `render` and the new `render_color` both call `render_with(d, file, &Palette)`, and every format string interpolates the palette. So `render` is byte-for-byte unchanged, and stripping the escapes from `render_color` gives exactly `render`.
- **Styles.**
  - The header is `{sev}error[CODE]{reset}{bold}: message{reset}`.
  - `-->`, the gutter `|`, the line numbers and `=` are bold blue.
  - A primary label's `^^^` and message take the severity colour (bold red or bold yellow). A secondary label's `---` and message are bold blue.
  - The words `note` and `hint` are bold.
  - The source text and the `file:line:col` location stay plain.
- **Driver.**
  - `lib.rs` adds `render_diagnostics_color` next to `render_diagnostics`. Both go through a private `render_all`, so the harness's plain calls don't change.
  - `main.rs` parses `--color=<when>` into `ColorChoice { Auto, Always, Never }`. `enabled()` resolves `auto` from `stderr().is_terminal()` and `NO_COLOR`. An unknown value is a usage error with exit 2.
  - `run` resolves the choice once and passes `color: bool` to `warn` and `report`. `report` colours the `error` of its summary line.
  - The usage text gains a `--color=<when>` line.
- **Docs.**
  - Chapter 16: an options-table row, and a paragraph on `auto`, terminals and `NO_COLOR`.
  - Chapter 17: a sentence on colour in its intro.
  - README status table: the old Plan 5 row is split into three, with "Coloured diagnostics" marked Implemented and `--color` added to the tool row.

**Files:**
- Modify: `crates/ferro_diag/src/lib.rs`
- Modify: `crates/ferro_diag/src/render.rs`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_driver/src/main.rs`
- Test: `crates/ferro_driver/tests/cli.rs`
- Modify: `docs/language/16-the-ferro-tool.md`
- Modify: `docs/language/17-errors.md`
- Modify: `docs/language/README.md`

**Interfaces:**
- Consumes: Plan 1's `ferro_diag::render`, `Diagnostic`, `SourceFile`; the driver's `run`, `warn` and `report`.
- Produces:
  - `ferro_diag::render_color(d: &Diagnostic, file: &SourceFile) -> String`, re-exported from `lib.rs`. The private `struct Palette` and `fn render_with(d, file, &Palette) -> String`.
  - `ferro_driver::render_diagnostics_color(diags: &[Diagnostic], file: &SourceFile) -> String`.
  - `main.rs`:
    - `Args.color: ColorChoice`;
    - `enum ColorChoice { Auto, Always, Never }` with `parse(&str) -> Result<ColorChoice, String>` and `enabled(self) -> bool`;
    - `render(diags, file, color: bool) -> String`;
    - `warn(&[Diagnostic], &SourceFile, color: bool)`;
    - `report(&[Diagnostic], &SourceFile, color: bool) -> ExitCode`.
  - The flag `--color=auto|always|never`.
  - The test file `crates/ferro_driver/tests/cli.rs`. It runs `env!("CARGO_BIN_EXE_ferro")` on a program written to `ferro_driver::temp_dir`, and later tasks copy its pattern.

- [ ] **Step 1: Write the failing tests**

Add `crates/ferro_driver/tests/cli.rs`. It writes a program with one E0201 error to a temporary directory and runs `ferro check` on it through the built binary, setting or removing `NO_COLOR` explicitly. Its five tests are:
- `--color=always` colours the header and the summary line;
- `--color=never` prints no `\x1b`;
- the default prints no `\x1b`, because stderr is a pipe;
- `--color=always` with `NO_COLOR=1` still colours;
- `--color=bogus` exits 2 with the message.

The three `ferro_diag` unit tests are in `render.rs`, so they come with the implementation in Step 3:
- `renders_error_in_color`;
- `renders_warning_in_color`;
- `color_without_escapes_is_plain`, which uses a `strip_escapes` helper.

Create `crates/ferro_driver/tests/cli.rs`:

```rust
//! Runs the built `ferro` binary to test its command-line behaviour.

use std::path::PathBuf;
use std::process::{Command, Output};

/// A program with one error (E0201), written to a fresh temporary directory.
fn bad_program() -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-cli").unwrap();
    let path = dir.join("bad.fe");
    std::fs::write(&path, "fn main() {\n    println(\"{}\", x)\n}\n").unwrap();
    path
}

/// Runs `ferro check bad.fe` with extra arguments and `NO_COLOR` set or
/// cleared. stderr is a pipe, never a terminal.
fn check(args: &[&str], no_color: Option<&str>) -> Output {
    let file = bad_program();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ferro"));
    cmd.arg("check").arg(&file).args(args);
    match no_color {
        Some(v) => cmd.env("NO_COLOR", v),
        None => cmd.env_remove("NO_COLOR"),
    };
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    out
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn color_always_colours_errors() {
    let out = check(&["--color=always"], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("\x1b[1;31merror[E0201]\x1b[0m"), "{err}");
    assert!(
        err.contains("\n\x1b[1;31merror\x1b[0m: could not compile `bad.fe`"),
        "{err}"
    );
}

#[test]
fn color_never_is_plain() {
    let out = check(&["--color=never"], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("error[E0201]"), "{err}");
    assert!(!err.contains('\x1b'), "{err}");
}

#[test]
fn color_auto_is_plain_on_a_pipe() {
    let out = check(&[], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.starts_with("error[E0201]"), "{err}");
    assert!(!err.contains('\x1b'), "{err}");
}

#[test]
fn color_always_overrides_no_color() {
    let out = check(&["--color=always"], Some("1"));
    assert!(stderr(&out).contains("\x1b[1;31merror"));
}

#[test]
fn unknown_color_value_is_a_usage_error() {
    let out = check(&["--color=bogus"], None);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("unknown `--color` value `bogus` (expected auto, always or never)")
    );
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_driver --test cli`

Expected: `cli.rs` compiles. 4 of its 5 tests fail, because the old driver rejects `--color=...` as ``unknown option `--color=always` `` with exit 2:
- `color_always_colours_errors` and `color_never_is_plain` fail with `left: Some(2)`, `right: Some(1)`;
- `color_always_overrides_no_color` finds no `\x1b[1;31merror`;
- `unknown_color_value_is_a_usage_error` gets exit 2 but not the ``unknown `--color` value `bogus` `` message.

`color_auto_is_plain_on_a_pipe` already passes.

- [ ] **Step 3: Implement**

Apply the changes below. The renderer's new unit tests are part of the `render.rs` diff.

Modify `crates/ferro_diag/src/lib.rs`:

```diff
diff --git a/crates/ferro_diag/src/lib.rs b/crates/ferro_diag/src/lib.rs
index f2e259d..b273329 100644
--- a/crates/ferro_diag/src/lib.rs
+++ b/crates/ferro_diag/src/lib.rs
@@ -6,6 +6,6 @@ mod source;
 mod span;
 
 pub use diagnostic::{Diagnostic, Diagnostics, Label, Severity};
-pub use render::render;
+pub use render::{render, render_color};
 pub use source::SourceFile;
 pub use span::Span;
```

Modify `crates/ferro_diag/src/render.rs`:

````diff
diff --git a/crates/ferro_diag/src/render.rs b/crates/ferro_diag/src/render.rs
index a5c012d..a4adf53 100644
--- a/crates/ferro_diag/src/render.rs
+++ b/crates/ferro_diag/src/render.rs
@@ -2,6 +2,36 @@ use std::fmt::Write;
 
 use crate::{Diagnostic, Label, Severity, SourceFile};
 
+/// ANSI SGR styles for the parts of a rendered diagnostic. Every styled
+/// span is closed with `reset`; the plain palette's strings are all empty, so
+/// plain and coloured output share one layout and can't drift apart.
+struct Palette {
+    error: &'static str,
+    warning: &'static str,
+    /// The message after the header, and the words `note` and `hint`.
+    bold: &'static str,
+    /// `-->`, the gutter, line numbers, `=` and secondary labels.
+    accent: &'static str,
+    reset: &'static str,
+}
+
+const PLAIN: Palette = Palette {
+    error: "",
+    warning: "",
+    bold: "",
+    accent: "",
+    reset: "",
+};
+
+/// The colours rustc uses.
+const COLOR: Palette = Palette {
+    error: "\x1b[1;31m",
+    warning: "\x1b[1;33m",
+    bold: "\x1b[1m",
+    accent: "\x1b[1;34m",
+    reset: "\x1b[0m",
+};
+
 /// Render a diagnostic in rustc style:
 ///
 /// ```text
@@ -12,12 +42,32 @@ use crate::{Diagnostic, Label, Severity, SourceFile};
 ///   |     ^ not found
 /// ```
 pub fn render(d: &Diagnostic, file: &SourceFile) -> String {
+    render_with(d, file, &PLAIN)
+}
+
+/// Render a diagnostic like [`render`], with ANSI colour escapes for a
+/// terminal. Stripping the escapes gives exactly the output of `render`.
+pub fn render_color(d: &Diagnostic, file: &SourceFile) -> String {
+    render_with(d, file, &COLOR)
+}
+
+fn render_with(d: &Diagnostic, file: &SourceFile, p: &Palette) -> String {
+    let Palette {
+        bold,
+        accent,
+        reset,
+        ..
+    } = p;
     let mut out = String::new();
-    let severity = match d.severity {
-        Severity::Error => "error",
-        Severity::Warning => "warning",
+    let (severity, sev) = match d.severity {
+        Severity::Error => ("error", p.error),
+        Severity::Warning => ("warning", p.warning),
     };
-    let _ = writeln!(out, "{severity}[{}]: {}", d.code, d.message);
+    let _ = writeln!(
+        out,
+        "{sev}{severity}[{}]{reset}{bold}: {}{reset}",
+        d.code, d.message
+    );
 
     let mut labels: Vec<&Label> = d.labels.iter().collect();
     labels.sort_by_key(|l| (l.span.lo, !l.primary));
@@ -31,32 +81,41 @@ pub fn render(d: &Diagnostic, file: &SourceFile) -> String {
 
     if let Some(main) = d.labels.iter().find(|l| l.primary).or(d.labels.first()) {
         let (line, col) = file.line_col(main.span.lo);
-        let _ = writeln!(out, "{pad}--> {}:{line}:{col}", file.name);
-        let _ = writeln!(out, "{pad} |");
+        let _ = writeln!(out, "{pad}{accent}-->{reset} {}:{line}:{col}", file.name);
+        let _ = writeln!(out, "{pad} {accent}|{reset}");
         for label in labels {
             let (line, col) = file.line_col(label.span.lo);
             let text = file.line_text(line);
-            let _ = writeln!(out, "{line:>width$} | {text}");
+            let _ = writeln!(out, "{accent}{line:>width$} |{reset} {text}");
             let (end_line, end_col) = file.line_col(label.span.hi);
             let len = if end_line == line {
                 end_col.saturating_sub(col).max(1)
             } else {
                 text.chars().count().saturating_sub(col - 1).max(1)
             };
-            let marker = if label.primary { "^" } else { "-" }.repeat(len);
+            let (marker, style) = if label.primary {
+                ("^", sev)
+            } else {
+                ("-", *accent)
+            };
+            let marker = marker.repeat(len);
             let message = if label.message.is_empty() {
                 String::new()
             } else {
                 format!(" {}", label.message)
             };
-            let _ = writeln!(out, "{pad} | {}{marker}{message}", " ".repeat(col - 1));
+            let _ = writeln!(
+                out,
+                "{pad} {accent}|{reset} {}{style}{marker}{message}{reset}",
+                " ".repeat(col - 1)
+            );
         }
     }
     for note in &d.notes {
-        let _ = writeln!(out, "{pad} = note: {note}");
+        let _ = writeln!(out, "{pad} {accent}={reset} {bold}note{reset}: {note}");
     }
     for hint in &d.hints {
-        let _ = writeln!(out, "{pad} = hint: {hint}");
+        let _ = writeln!(out, "{pad} {accent}={reset} {bold}hint{reset}: {hint}");
     }
     out
 }
@@ -89,6 +148,105 @@ error[E0301]: use of moved value `c`
         assert_eq!(render(&d, &file), expected);
     }
 
+    /// The use-after-move example from `renders_primary_and_secondary_labels`,
+    /// with a note added.
+    fn moved_value() -> (Diagnostic, SourceFile) {
+        let src = "fn main() {\n    let c = 1\n    let d = c\n    println(c)\n}\n";
+        let file = SourceFile::new("main.fe", src);
+        let moved = src.find("= c").unwrap() as u32 + 2;
+        let used = src.find("println(c)").unwrap() as u32 + 8;
+        let d = Diagnostic::error("E0301", "use of moved value `c`")
+            .primary(Span::new(used, used + 1), "used after move")
+            .secondary(Span::new(moved, moved + 1), "value moved here")
+            .note("`c` has a type that is moved, not copied")
+            .hint("use `c.clone()` if you need two copies");
+        (d, file)
+    }
+
+    fn unreachable_arm() -> (Diagnostic, SourceFile) {
+        let src = "fn f(n: int) {\n    match n {\n        _ => {}\n        1 => {}\n    }\n}\n";
+        let file = SourceFile::new("main.fe", src);
+        let one = src.find("1 =>").unwrap() as u32;
+        let d = Diagnostic::warning("W0402", "unreachable pattern")
+            .primary(Span::new(one, one + 1), "this arm can never run")
+            .note("the arms above it already match every value it matches");
+        (d, file)
+    }
+
+    /// Removes ANSI SGR escapes (`ESC [ ... m`).
+    fn strip_escapes(s: &str) -> String {
+        let mut out = String::new();
+        let mut chars = s.chars();
+        while let Some(c) = chars.next() {
+            if c == '\x1b' {
+                assert_eq!(chars.next(), Some('['));
+                for c in chars.by_ref() {
+                    if c == 'm' {
+                        break;
+                    }
+                }
+            } else {
+                out.push(c);
+            }
+        }
+        out
+    }
+
+    #[test]
+    fn renders_error_in_color() {
+        let (d, file) = moved_value();
+        let expected = "\
+\x1b[1;31merror[E0301]\x1b[0m\x1b[1m: use of moved value `c`\x1b[0m
+ \x1b[1;34m-->\x1b[0m main.fe:4:13
+  \x1b[1;34m|\x1b[0m
+\x1b[1;34m3 |\x1b[0m     let d = c
+  \x1b[1;34m|\x1b[0m             \x1b[1;34m- value moved here\x1b[0m
+\x1b[1;34m4 |\x1b[0m     println(c)
+  \x1b[1;34m|\x1b[0m             \x1b[1;31m^ used after move\x1b[0m
+  \x1b[1;34m=\x1b[0m \x1b[1mnote\x1b[0m: `c` has a type that is moved, not copied
+  \x1b[1;34m=\x1b[0m \x1b[1mhint\x1b[0m: use `c.clone()` if you need two copies
+";
+        assert_eq!(render_color(&d, &file), expected);
+    }
+
+    #[test]
+    fn renders_warning_in_color() {
+        let (d, file) = unreachable_arm();
+        let expected = "\
+\x1b[1;33mwarning[W0402]\x1b[0m\x1b[1m: unreachable pattern\x1b[0m
+ \x1b[1;34m-->\x1b[0m main.fe:4:9
+  \x1b[1;34m|\x1b[0m
+\x1b[1;34m4 |\x1b[0m         1 => {}
+  \x1b[1;34m|\x1b[0m         \x1b[1;33m^ this arm can never run\x1b[0m
+  \x1b[1;34m=\x1b[0m \x1b[1mnote\x1b[0m: the arms above it already match every value it matches
+";
+        assert_eq!(render_color(&d, &file), expected);
+    }
+
+    #[test]
+    fn color_without_escapes_is_plain() {
+        let empty = SourceFile::new("main.fe", "");
+        let no_labels =
+            Diagnostic::error("E0211", "no `main` function").note("every program needs one");
+        let src = "fn f() {\n    1 +\n        2\n}\n";
+        let multi_line = SourceFile::new("multi.fe", src);
+        let lo = src.find('1').unwrap() as u32;
+        let hi = src.find('2').unwrap() as u32 + 1;
+        let spanning = Diagnostic::error("E0202", "mismatched types")
+            .primary(Span::new(lo, hi), "expected `()`, found `int`");
+        let cases = [
+            moved_value(),
+            unreachable_arm(),
+            (no_labels, empty),
+            (spanning, multi_line),
+        ];
+        for (d, file) in &cases {
+            let colored = render_color(d, file);
+            assert!(colored.contains('\x1b'));
+            assert_eq!(strip_escapes(&colored), render(d, file));
+        }
+    }
+
     #[test]
     fn renders_without_labels() {
         let file = SourceFile::new("main.fe", "");
````

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index 69153db..ffbf906 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -134,10 +134,25 @@ pub fn compile_to_c(
     })
 }
 
+/// Render diagnostics as plain text, separated by blank lines.
 pub fn render_diagnostics(diags: &[Diagnostic], file: &SourceFile) -> String {
+    render_all(diags, file, ferro_diag::render)
+}
+
+/// Render diagnostics like [`render_diagnostics`], with ANSI colours for a
+/// terminal.
+pub fn render_diagnostics_color(diags: &[Diagnostic], file: &SourceFile) -> String {
+    render_all(diags, file, ferro_diag::render_color)
+}
+
+fn render_all(
+    diags: &[Diagnostic],
+    file: &SourceFile,
+    render: fn(&Diagnostic, &SourceFile) -> String,
+) -> String {
     diags
         .iter()
-        .map(|d| ferro_diag::render(d, file))
+        .map(|d| render(d, file))
         .collect::<Vec<_>>()
         .join("\n")
 }
```

Modify `crates/ferro_driver/src/main.rs`:

```diff
diff --git a/crates/ferro_driver/src/main.rs b/crates/ferro_driver/src/main.rs
index 3ecd7ad..da07cad 100644
--- a/crates/ferro_driver/src/main.rs
+++ b/crates/ferro_driver/src/main.rs
@@ -1,9 +1,10 @@
 //! `ferro` command-line interface.
 
+use std::io::IsTerminal;
 use std::path::{Path, PathBuf};
 use std::process::{Command, ExitCode};
 
-use ferro_diag::SourceFile;
+use ferro_diag::{Diagnostic, Severity, SourceFile};
 use ferro_driver::{BuildError, BuildOptions, Timings};
 
 const USAGE: &str = "\
@@ -19,6 +20,7 @@ options:
   --emit=c       also write the generated C to <name>.c
   --timings      print time spent in each compiler stage
   --cc=<path>    C compiler to use (default: $CC, tcc, cc)
+  --color=<when> colour diagnostics: auto, always or never (default: auto)
   -o <path>      output path for `build` (default: <name>)
 ";
 
@@ -30,6 +32,41 @@ struct Args {
     timings: bool,
     cc: Option<String>,
     out: Option<PathBuf>,
+    color: ColorChoice,
+}
+
+/// When to colour diagnostics, from `--color`.
+#[derive(Clone, Copy)]
+enum ColorChoice {
+    /// Colour when stderr is a terminal and `NO_COLOR` is unset or empty.
+    Auto,
+    Always,
+    Never,
+}
+
+impl ColorChoice {
+    fn parse(value: &str) -> Result<ColorChoice, String> {
+        match value {
+            "auto" => Ok(ColorChoice::Auto),
+            "always" => Ok(ColorChoice::Always),
+            "never" => Ok(ColorChoice::Never),
+            _ => Err(format!(
+                "unknown `--color` value `{value}` (expected auto, always or never)"
+            )),
+        }
+    }
+
+    /// Whether to colour what we print to stderr.
+    fn enabled(self) -> bool {
+        match self {
+            ColorChoice::Always => true,
+            ColorChoice::Never => false,
+            ColorChoice::Auto => {
+                std::io::stderr().is_terminal()
+                    && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
+            }
+        }
+    }
 }
 
 fn parse_args() -> Result<Args, String> {
@@ -46,6 +83,7 @@ fn parse_args() -> Result<Args, String> {
         timings: false,
         cc: None,
         out: None,
+        color: ColorChoice::Auto,
     };
     let mut file = None;
     while let Some(a) = it.next() {
@@ -55,6 +93,9 @@ fn parse_args() -> Result<Args, String> {
             "--timings" => args.timings = true,
             "-o" => args.out = Some(it.next().ok_or("`-o` needs a path")?.into()),
             _ if a.starts_with("--cc=") => args.cc = Some(a["--cc=".len()..].to_string()),
+            _ if a.starts_with("--color=") => {
+                args.color = ColorChoice::parse(&a["--color=".len()..])?;
+            }
             _ if a.starts_with('-') => return Err(format!("unknown option `{a}`")),
             _ if file.is_none() => file = Some(PathBuf::from(a)),
             _ => return Err(format!("unexpected argument `{a}`")),
@@ -111,13 +152,14 @@ fn main() -> ExitCode {
 }
 
 fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> ExitCode {
+    let color = args.color.enabled();
     if args.command == "check" {
         return match ferro_driver::check(file, timings) {
             Ok(fe) => {
-                warn(&fe.warnings, file);
+                warn(&fe.warnings, file, color);
                 ExitCode::SUCCESS
             }
-            Err(diags) => report(&diags, file),
+            Err(diags) => report(&diags, file, color),
         };
     }
     if args.emit_c {
@@ -129,7 +171,7 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
                     return ExitCode::from(1);
                 }
             }
-            Err(diags) => return report(&diags, file),
+            Err(diags) => return report(&diags, file, color),
         }
     }
     let opts = BuildOptions {
@@ -150,14 +192,14 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
     };
     let code = match ferro_driver::build_executable(file, &out, &opts, timings) {
         Ok(warnings) => {
-            warn(&warnings, file);
+            warn(&warnings, file, color);
             if args.command == "run" {
                 execute(&out)
             } else {
                 ExitCode::SUCCESS
             }
         }
-        Err(BuildError::Compile(diags)) => report(&diags, file),
+        Err(BuildError::Compile(diags)) => report(&diags, file, color),
         Err(BuildError::Io(e)) => {
             eprintln!("error: {e}");
             ExitCode::from(1)
@@ -173,12 +215,21 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
     code
 }
 
+/// Renders diagnostics for stderr, coloured if `color`.
+fn render(diags: &[Diagnostic], file: &SourceFile, color: bool) -> String {
+    if color {
+        ferro_driver::render_diagnostics_color(diags, file)
+    } else {
+        ferro_driver::render_diagnostics(diags, file)
+    }
+}
+
 /// Prints warnings from a successful compile to stderr.
-fn warn(warnings: &[ferro_diag::Diagnostic], file: &SourceFile) {
+fn warn(warnings: &[Diagnostic], file: &SourceFile, color: bool) {
     if warnings.is_empty() {
         return;
     }
-    eprint!("{}", ferro_driver::render_diagnostics(warnings, file));
+    eprint!("{}", render(warnings, file, color));
     eprintln!(
         "\nwarning: `{}` generated {} warning(s)",
         file.name,
@@ -186,14 +237,20 @@ fn warn(warnings: &[ferro_diag::Diagnostic], file: &SourceFile) {
     );
 }
 
-fn report(diags: &[ferro_diag::Diagnostic], file: &SourceFile) -> ExitCode {
-    eprint!("{}", ferro_driver::render_diagnostics(diags, file));
+/// Prints a failed compile's diagnostics and summary line to stderr.
+fn report(diags: &[Diagnostic], file: &SourceFile, color: bool) -> ExitCode {
+    eprint!("{}", render(diags, file, color));
     let n = diags
         .iter()
-        .filter(|d| d.severity == ferro_diag::Severity::Error)
+        .filter(|d| d.severity == Severity::Error)
         .count();
+    let error = if color {
+        "\x1b[1;31merror\x1b[0m"
+    } else {
+        "error"
+    };
     eprintln!(
-        "\nerror: could not compile `{}` due to {n} previous error(s)",
+        "\n{error}: could not compile `{}` due to {n} previous error(s)",
         file.name
     );
     ExitCode::from(1)
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including the `ferro_diag` tests `renders_error_in_color`, `renders_warning_in_color` and `color_without_escapes_is_plain` (with the unchanged plain-render tests), and the five `cli` tests `color_always_colours_errors`, `color_never_is_plain`, `color_auto_is_plain_on_a_pipe`, `color_always_overrides_no_color` and `unknown_color_value_is_a_usage_error`.

- [ ] **Step 5: Update the language documentation**

Add the `--color` row and the `NO_COLOR` paragraph to chapter 16, the colour sentence to chapter 17's intro, and split the README's Plan 5 status row into three rows, marking coloured diagnostics implemented.

Modify `docs/language/16-the-ferro-tool.md`:

```diff
diff --git a/docs/language/16-the-ferro-tool.md b/docs/language/16-the-ferro-tool.md
index 80ccf33..1ea21f6 100644
--- a/docs/language/16-the-ferro-tool.md
+++ b/docs/language/16-the-ferro-tool.md
@@ -21,6 +21,9 @@ All three commands print warnings to stderr. Warnings don't change the exit stat
 | `--emit=c` | Also write the generated C to `<name>.c` in the current directory, for curiosity or debugging. |
 | `--timings` | Print the time spent in each compiler stage to stderr. |
 | `--cc=<path>` | The C compiler to use. The default is `$CC`, then `tcc` (debug builds only, when installed), then `cc`. |
+| `--color=<when>` | When to colour errors and warnings: `auto` (the default), `always` or `never`. |
+
+With `--color=auto`, `ferro` colours its diagnostics only when stderr is a terminal, so output piped to a file or another program stays plain. It also respects the [`NO_COLOR`](https://no-color.org) convention: if the `NO_COLOR` environment variable is set to anything but the empty string, `auto` prints no colour. `--color=always` colours even then.
 
 ## How it compiles
 
```

Modify `docs/language/17-errors.md`:

````diff
diff --git a/docs/language/17-errors.md b/docs/language/17-errors.md
index ef31c9c..b9ec152 100644
--- a/docs/language/17-errors.md
+++ b/docs/language/17-errors.md
@@ -10,6 +10,8 @@ error[E0201]: cannot find value `x` in this scope
   |     ^ not found in this scope
 ```
 
+On a terminal, the output is coloured the way rustc colours it: errors are red and warnings yellow, the `^^^` under the problem takes the same colour, and the line numbers and the `---` under related places are blue. Output piped to a file or another program is plain text; [`--color`](16-the-ferro-tool.md) changes this.
+
 The compiler reports as many independent errors as it can in one run.
 
 Warnings (codes starting with `W`) print the same way, but with `warning[...]`. They don't stop the program from compiling. `ferro run`, `build` and `check` print them to stderr.
````

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 42da371..c950264 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -70,8 +70,10 @@ $ ferro run fib.fe
 | `Vec[T]`, `vec[...]`, indexing with bounds checks, `String.chars`/`split_whitespace` | Implemented |
 | `for` loops over integer ranges, `&v` and `&mut v`; loop-variable borrows | Implemented |
 | `read_line`, `read_file` | Implemented |
-| The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc` | Implemented |
-| Example programs in `examples/`, coloured diagnostics, compile-speed benchmark | Planned (Plan 5) |
+| The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc`, `--color` | Implemented |
+| Coloured diagnostics | Implemented |
+| Example programs in `examples/` | Planned (Plan 5) |
+| Compile-speed benchmark | Planned (Plan 5) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
 | Goroutines and channels | Planned (v0.4) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat(diag): coloured diagnostics and --color"
```

---

### Task 2: Precise diagnostic locations, hints for mechanical fixes, and safe driver errors

Makes diagnostics point where spec §4 says, adds its hints, and fixes the driver gaps the spec audit found.

**E0301 points at the operand.** The borrow checker blames the FIR statement or call that uses a local. Lowering passed some operands straight to their consumer, so a moved local used there was blamed on the whole call, literal or statement. Those operands were:
- the last call argument;
- the last aggregate or variant element;
- `print` arguments;
- the string operands of `+`/`==`;
- branch conditions.

The fix has these parts:
- **`spanned_operand(e)`.** It is like `operand`, but a place expression whose root local isn't Copy (`s`, `c.name`, `c.n`, `*b`) is first read into a temporary with `e`'s span. Copy locals stay temp-free.
- **Where it is used:**
  - the last operand in `operands()`;
  - the Copy branch of `borrowed_operands()`;
  - `scoped_operand` (if, while and guard conditions);
  - `short_circuit`.
- **`borrowed_operands()`.** A non-Copy place in a movable local is borrowed into a `&T` temporary with the operand's span, as indexed print arguments already were.
- **`&String`.** Sema interns `&String` for string `+`/`==`/`!=` (`intern_string_ref`), so that borrow is always possible.

So `println("{}", c.name)` reports 8:19, as in the spec, and "value moved here" for `take(c)` labels `c`. Some FIR pretty and drop-elaboration unit tests change only by the added temporaries.

**Column-precise fail tests.** The harness parses `// error: CODE @ LINE[:COL]` into `Reported { code, line, col: Option<usize> }`, and failure messages print lists like `E0301 @ 17:19`. `matches_annotations` matches the annotations with a column first.

**Hints** (spec §4; `ferro_sema/src/hints.rs` is new):
- **Mismatches.** `expect` and `expect_arg` now go through `coerce_expr(e, found, expected)`, which adds `mismatch_hint`:
  - ``borrow it: `&x` `` or ``borrow it: `&mut x` `` (``borrow it with `&` `` for a non-place);
  - ``convert it: `a.as_i64()` `` between numeric types (never on a number literal);
  - ``write it as a float literal: `1.0` `` for an integer literal where a float is expected.
- **Similar names.** ``a similar name exists: `x` `` for unknown locals, functions (user and built-in), types, fields, methods (user, `String`, `Vec`, `Option`/`Result`), associated functions and variants. It uses `edit_distance` (Levenshtein over chars) and `similar_name`.
- **A method named like a field.** `v.len` is E0224 with the hint `` `len` is a method; call it: `v.len()` `` (`v.push(..)` for a method that takes arguments).

**Driver gaps.**
- **A. The source can't be overwritten.**
  - `parse_args` requires a `.fe` extension; otherwise it is exit 2.
  - `build -o X`, where `X` canonicalizes to the input, is exit 1.
- **B. Environment errors aren't ICEs.**
  - `check_output_path` runs after `compile_to_c` and before cc. It reports ``cannot write `<path>`: <reason>`` for a directory, a missing directory, or a parent that is a file.
  - A C compiler that can't start is ``could not run the C compiler `<cc>`: ...``.
  - `BuildError::CcFailed` becomes `{ cc, stderr }`, and the ICE names the compiler.
- **C. Deep expressions.** `check` runs on a 256 MiB thread (`on_compiler_stack`), so a 3000-term sum and 500 nested parentheses compile in the harness, and a 5000-term sum through the binary.
- **Plan 4 leftover.** Chapter 12 says `unwrap_or` always evaluates its argument eagerly, after reading the receiver.

**Files:**
- Modify: `crates/ferro_borrowck/src/check.rs`
- Modify: `crates/ferro_borrowck/src/drops.rs`
- Modify: `crates/ferro_borrowck/src/init.rs`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_driver/src/main.rs`
- Test: `crates/ferro_driver/tests/driver_errors.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Create: `crates/ferro_sema/src/hints.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/option.rs`
- Modify: `crates/ferro_sema/src/pat.rs`
- Modify: `crates/ferro_sema/src/string.rs`
- Modify: `crates/ferro_sema/src/vec.rs`
- Modify: `crates/ferro_tests/tests/harness.rs`
- Modify: `docs/language/12-option-and-result.md`
- Modify: `docs/language/16-the-ferro-tool.md`
- Modify: `docs/language/17-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/hint_method_as_field.fe`
- Test: `tests/fail/hint_mismatches.fe`
- Test: `tests/fail/hint_similar_names.fe`
- Test: `tests/fail/move_locations.fe`
- Test: `tests/run/deep_expressions.fe`

**Interfaces:**
- Consumes: Task 1's driver `main.rs` (`run`, `report`) and `render_diagnostics`; Plan 4's `borrowed_operands`, `place_span`, `is_place_expr`, `Checker::{coerce, expect, expect_arg, can_convert}`.
- Produces:
  - **Driver library:**
    - `pub const COMPILER_STACK_SIZE: usize = 256 * 1024 * 1024`;
    - the private `on_compiler_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T`;
    - `check` now wraps the private `check_here`;
    - `BuildError::CcFailed { cc: String, stderr: String }` (was `CcFailed(String)`);
    - the private `check_output_path(&Path) -> Result<(), BuildError>`, called by `build_executable`.
  - **Driver binary:** the `.fe` check in `parse_args`; `is_same_file(out: &Path, input: &Path) -> bool`; the new ICE and error texts.
  - **Sema `hints.rs`:**
    - `pub(crate) fn edit_distance(&str, &str) -> usize`;
    - `pub(crate) fn similar_name<'c>(name: &str, candidates: impl IntoIterator<Item = &'c str>) -> Option<&'c str>`;
    - `Checker::similar_name_hint(&self, Diagnostic, Symbol, candidates) -> Diagnostic`;
    - the candidate lists `local_names`, `fn_names`, `type_names`, `field_names(Ty)`, `variant_names(Ty)` and `user_method_names(Ty, with_receiver: bool)`;
    - `unknown_field_hint(&mut self, Diagnostic, base: ExprId, Ty, Symbol) -> Diagnostic`;
    - `expr_text(ExprId) -> Option<String>`;
    - `mismatch_hint(ExprId, found: Ty, expected: Ty) -> Option<String>`.
  - **Sema `check.rs`:** `Checker::coerce_expr(e, found, expected) -> bool`, the private `mismatch(found, expected, Span, Option<String>)` and `fn fits(Ty, Ty) -> bool`. `can_convert` becomes `pub(crate)`.
  - **Sema `expr.rs`:** `intern_string_ref(Option<Ty>)`.
  - **FIR lowering:** `FnLowerer::{in_movable_local(&Place) -> bool, spanned_operand(ExprId) -> Operand}`.
  - **Harness:**
    - `struct Reported { code: String, line: usize, col: Option<usize> }` with `Display`;
    - `list(&[Reported]) -> String`;
    - `parse_errors(&str) -> Vec<Reported>`;
    - `matches_annotations(expected: &[Reported], got: &[Reported]) -> bool`.
  - Error codes: none new. E0201, E0202, E0204, E0224, E0225 and E0234 gain hints.

- [ ] **Step 1: Write the failing tests**

Add the files below. The harness change (`crates/ferro_tests/tests/harness.rs`) is under a `tests/` directory, so it comes in this step: it teaches the fail pass the `@ LINE:COL` form.

- **`tests/fail/move_locations.fe`** pins the E0301 column for every position an operand can take:
  - `println`;
  - a call argument;
  - a method receiver;
  - a struct literal field;
  - a `vec[...]` element;
  - a `return` value;
  - an `if` condition;
  - a Copy field in `println`;
  - a string `+`.
- **`hint_mismatches.fe`, `hint_similar_names.fe` and `hint_method_as_field.fe`** give the hinted errors with their columns. The harness checks codes and positions only, so their hint text is pinned by the sema unit tests in Step 3.
- **`tests/run/deep_expressions.fe`** is a 3000-term sum and 500 nested parentheses.
- **`crates/ferro_driver/tests/driver_errors.rs`** runs the binary in a temporary project:
  - a non-`.fe` input is exit 2, and the source is unchanged;
  - `-o` equal to the input is exit 1;
  - an output that is a directory, `missing/a` and `a.fe/x` give ``cannot write`` with exit 1;
  - a missing `--cc` gives ``could not run the C compiler`` with exit 1;
  - `--cc=false` gives the exact ICE text with exit 101;
  - a 5000-term sum with 2000 nested parentheses checks.

Create `crates/ferro_driver/tests/driver_errors.rs`:

```rust
//! Errors the `ferro` binary reports itself, about its input, its output
//! and the C compiler: none of them may lose the user's source file or be
//! reported as an internal compiler error unless they are one.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HELLO: &str = "fn main() {\n    println(\"hi\")\n}\n";

/// A fresh directory holding `files`, as (name, contents).
fn project(files: &[(&str, &str)]) -> PathBuf {
    let dir = ferro_driver::temp_dir("ferro-driver-errors").unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

/// Runs `ferro` with `args` in `dir`.
fn ferro(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(args)
        .current_dir(dir)
        .env_remove("CC")
        .output()
        .unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn input_must_be_a_fe_file() {
    let dir = project(&[("prog", HELLO), ("prog.txt", HELLO)]);
    for (args, name) in [
        (&["build", "prog"][..], "prog"),
        (&["run", "prog.txt"][..], "prog.txt"),
        (&["check", "prog.txt"][..], "prog.txt"),
    ] {
        let out = ferro(&dir, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
        assert!(
            stderr(&out).starts_with(&format!(
                "error: `{name}` is not a Ferro source file (expected a `.fe` extension)\n"
            )),
            "{}",
            stderr(&out)
        );
    }
    // `build prog` used to write the executable over the source.
    assert_eq!(std::fs::read_to_string(dir.join("prog")).unwrap(), HELLO);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_refuses_to_overwrite_the_input() {
    let dir = project(&[("a.fe", HELLO)]);
    for o in ["a.fe", "./a.fe"] {
        let out = ferro(&dir, &["build", "a.fe", "-o", o]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert_eq!(
            stderr(&out),
            format!("error: the output path `{o}` is the input file\n")
        );
    }
    assert_eq!(std::fs::read_to_string(dir.join("a.fe")).unwrap(), HELLO);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unwritable_output_is_an_error_not_an_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    std::fs::create_dir(dir.join("out")).unwrap();
    for (o, reason) in [
        ("out", "it is a directory"),
        ("missing/a", "No such file or directory"),
        ("a.fe/x", "`a.fe` is not a directory"),
    ] {
        let out = ferro(&dir, &["build", "a.fe", "-o", o]);
        assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
        assert!(
            stderr(&out).starts_with(&format!("error: cannot write `{o}`: {reason}")),
            "{}",
            stderr(&out)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_c_compiler_is_an_error_not_an_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    let out = ferro(&dir, &["build", "a.fe", "--cc=./no-such-cc"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).starts_with("error: could not run the C compiler `./no-such-cc`: "),
        "{}",
        stderr(&out)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn failing_c_compiler_is_named_in_the_ice() {
    let dir = project(&[("a.fe", HELLO)]);
    let out = ferro(&dir, &["build", "a.fe", "--cc=false"]);
    assert_eq!(out.status.code(), Some(101), "{}", stderr(&out));
    assert_eq!(
        stderr(&out),
        "internal compiler error in cc: the generated C failed to compile with `false`\n\
         (the C compiler printed nothing)\n\
         note: if `--cc` or `$CC` names an unusual C compiler, that may be the cause; \
         otherwise this is a bug in ferro\n"
    );
    assert!(!dir.join("a").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deeply_nested_expressions_do_not_overflow_the_stack() {
    // Each term nests the sum one level deeper on its left.
    let sum = vec!["1"; 5000].join(" + ");
    let parens = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
    let src = format!("fn main() {{\n    let a = {sum}\n    let b = {parens}\n}}\n");
    let dir = project(&[("deep.fe", &src)]);
    let out = ferro(&dir, &["check", "deep.fe"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);
}
```

Modify `crates/ferro_tests/tests/harness.rs`:

```diff
diff --git a/crates/ferro_tests/tests/harness.rs b/crates/ferro_tests/tests/harness.rs
index 3bca15e..f52f0ac 100644
--- a/crates/ferro_tests/tests/harness.rs
+++ b/crates/ferro_tests/tests/harness.rs
@@ -28,8 +28,10 @@
 //!
 //! `tests/fail/*.fe`: must produce exactly the listed errors and warnings:
 //! `// error: E0201 @ 3` means error code E0201 with its primary label on
-//! line 3, and `// warning: W0402 @ 7` a warning on line 7. A file with only
-//! warnings compiles. `tests/run` programs must compile without warnings.
+//! line 3, and `// warning: W0402 @ 7` a warning on line 7. A column pins
+//! the label's start too: `// error: E0301 @ 8:19` means line 8, column 19
+//! (1-based, counting chars). A file with only warnings compiles.
+//! `tests/run` programs must compile without warnings.
 
 use std::io::Write;
 use std::path::{Path, PathBuf};
@@ -108,9 +110,34 @@ fn parse_expect(src: &str) -> Expect {
     }
 }
 
-/// The `// error:` and `// warning:` annotations, as (code, line).
-fn parse_errors(src: &str) -> Vec<(String, usize)> {
-    let mut errors: Vec<(String, usize)> = src
+/// A diagnostic, or an annotation that expects one: its code, and where
+/// its primary label starts. An annotation without a column matches any
+/// column on its line.
+#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
+struct Reported {
+    code: String,
+    line: usize,
+    col: Option<usize>,
+}
+
+impl std::fmt::Display for Reported {
+    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
+        write!(f, "{} @ {}", self.code, self.line)?;
+        match self.col {
+            Some(col) => write!(f, ":{col}"),
+            None => Ok(()),
+        }
+    }
+}
+
+fn list(reported: &[Reported]) -> String {
+    let items: Vec<String> = reported.iter().map(|r| r.to_string()).collect();
+    format!("[{}]", items.join(", "))
+}
+
+/// The `// error:` and `// warning:` annotations.
+fn parse_errors(src: &str) -> Vec<Reported> {
+    let mut errors: Vec<Reported> = src
         .lines()
         .filter_map(|l| {
             l.split_once("// error:")
@@ -118,19 +145,45 @@ fn parse_errors(src: &str) -> Vec<(String, usize)> {
                 .map(|(_, rest)| rest)
         })
         .map(|rest| {
-            let (code, line) = rest
-                .split_once('@')
-                .expect("expected `// error: CODE @ LINE` or `// warning: CODE @ LINE`");
-            (
-                code.trim().to_string(),
-                line.trim().parse().expect("bad line number"),
-            )
+            let (code, at) = rest.split_once('@').expect(
+                "expected `// error: CODE @ LINE[:COL]` or `// warning: CODE @ LINE[:COL]`",
+            );
+            let (line, col) = match at.trim().split_once(':') {
+                Some((line, col)) => (line, Some(col.parse().expect("bad column number"))),
+                None => (at.trim(), None),
+            };
+            Reported {
+                code: code.trim().to_string(),
+                line: line.parse().expect("bad line number"),
+                col,
+            }
         })
         .collect();
     errors.sort();
     errors
 }
 
+/// Whether the diagnostics `got` (all with columns) are exactly the
+/// `expected` annotations. Annotations with a column are matched first,
+/// so one without a column can't take the diagnostic another one pins.
+fn matches_annotations(expected: &[Reported], got: &[Reported]) -> bool {
+    let mut left = got.to_vec();
+    let (pinned, loose): (Vec<&Reported>, Vec<&Reported>) =
+        expected.iter().partition(|e| e.col.is_some());
+    for e in pinned.into_iter().chain(loose) {
+        let hit = left.iter().position(|g| {
+            g.code == e.code && g.line == e.line && (e.col.is_none() || g.col == e.col)
+        });
+        match hit {
+            Some(i) => {
+                left.remove(i);
+            }
+            None => return false,
+        }
+    }
+    left.is_empty()
+}
+
 /// Builds and runs one `tests/run` program; `Err` describes the failure.
 fn run_one(path: &Path, out_dir: &Path, sanitize: bool, cc: &Option<String>) -> Result<(), String> {
     let file = load(path);
@@ -369,18 +422,24 @@ fn fail_tests() {
             failures.push(format!("{}: the compiler panicked", file.name));
             continue;
         };
-        let mut got: Vec<(String, usize)> = diags
+        let mut got: Vec<Reported> = diags
             .iter()
             .map(|d| {
-                let line = d.primary_span().map(|s| file.line_col(s.lo).0).unwrap_or(0);
-                (d.code.to_string(), line)
+                let (line, col) = d.primary_span().map_or((0, 0), |s| file.line_col(s.lo));
+                Reported {
+                    code: d.code.to_string(),
+                    line,
+                    col: Some(col),
+                }
             })
             .collect();
         got.sort();
-        if got != expected {
+        if !matches_annotations(&expected, &got) {
             failures.push(format!(
-                "{}: expected {expected:?}, got {got:?}\n{}",
+                "{}: expected {}, got {}\n{}",
                 file.name,
+                list(&expected),
+                list(&got),
                 ferro_driver::render_diagnostics(&diags, &file)
             ));
         }
```

Create `tests/fail/hint_method_as_field.fe`:

```ferro
// A method named without its parentheses is an unknown field (E0224); the
// hint shows the call.
type Counter struct { n: int }

impl Counter {
    fn get(&self) -> int { self.n }
}

fn main() {
    let c = Counter { n: 1 }
    let v = vec[1, 2, 3]
    let s = "text"
    let a = c.get // error: E0224 @ 13:15
    let b = v.len // error: E0224 @ 14:15
    let d = s.is_empty // error: E0224 @ 15:15
}
```

Create `tests/fail/hint_mismatches.fe`:

```ferro
// E0202 with a hint when a mechanical fix exists: borrow the argument,
// convert between numeric types, or write a float literal.
type Point struct { x: int, y: int }

fn show(p: &Point) {}
fn shift(p: &mut Point) {}
fn wide(n: i64) -> i64 { n }

fn main() {
    var p = Point { x: 1, y: 2 }
    show(p) // error: E0202 @ 11:10
    shift(p) // error: E0202 @ 12:11
    let small: i32 = 7
    let big: i64 = small // error: E0202 @ 14:20
    let n = wide(small + 1) // error: E0202 @ 15:18
    let ratio: f64 = 2 // error: E0202 @ 16:22
    let half = ratio / 2 // error: E0202 @ 17:24
}
```

Create `tests/fail/hint_similar_names.fe`:

```ferro
// Names that aren't found, with a similar one suggested: a variable, a
// function, a type, a field, a method, an associated function and a
// variant.
type Rect struct { width: int, height: int }
type Shape enum { Square, Circle }

impl Rect {
    fn area(&self) -> int { self.width * self.height }
    fn square(side: int) -> Rect { Rect { width: side, height: side } }
}

fn main() {
    let count = 3
    let r = Rect { width: 2, hieght: 3 } // error: E0224 @ 14:30
    // error: E0221 @ 14
    println("{}", cuont) // error: E0201 @ 16:19
    printn("{}", count) // error: E0201 @ 17:5
    let s: Rec = Rect.square(2) // error: E0204 @ 18:12
    let w = r.widht // error: E0224 @ 19:15
    let a = r.aera() // error: E0225 @ 20:15
    let q = Rect.sqaure(2) // error: E0225 @ 21:18
    let c = Shape.Cirle // error: E0234 @ 22:19
}
```

Create `tests/fail/move_locations.fe`:

```ferro
// E0301 points at the use itself, not at the call, literal or statement
// around it. The column after the line pins where the label starts.
type Card struct {
    name: String,
    rank: int,
}

impl Card {
    fn into_rank(self) -> int { self.rank }
}

fn take(c: Card) {}
fn keep(s: String) -> String { s }

fn in_println(c: Card) {
    take(c)
    println("{}", c.name) // error: E0301 @ 17:19
}

fn as_argument(s: String) {
    let t = s
    let u = keep(s) // error: E0301 @ 22:18
}

fn as_receiver(c: Card) {
    take(c)
    let n = c.into_rank() // error: E0301 @ 27:13
}

fn in_struct_literal(s: String) {
    let t = s
    let c = Card { name: s, rank: 1 } // error: E0301 @ 32:26
}

fn in_vec_literal(s: String) {
    let t = s
    let v = vec["a", s] // error: E0301 @ 37:22
}

fn as_return_value(s: String) -> String {
    let t = s
    return s // error: E0301 @ 42:12
}

fn in_condition(c: Card) {
    take(c)
    if c.rank > 1 { // error: E0301 @ 47:8
        println("high")
    }
}

fn copy_field_as_argument(c: Card) {
    take(c)
    println("{}", c.rank + 1) // error: E0301 @ 54:19
}

fn in_string_concat(s: String) {
    let t = s
    let u = "x" + s // error: E0301 @ 59:19
}

fn main() {}
```

Create `tests/run/deep_expressions.fe`:

```ferro
// Deeply nested expressions compile: the compiler runs on a thread with
// a large stack, so a long chain of operators (a 3000-term sum, nested
// 3000 deep on its left side) or deeply nested parentheses don't
// overflow it.
fn main() {
    let sum = 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 +
        1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1
    println("{}", sum)
    let nested = ((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((2))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))
    println("{}", nested)
}

// expect:
// 3000
// 2
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_driver --test driver_errors; cargo test -p ferro_tests -- fail_tests; cargo test -p ferro_tests`

Expected: **`driver_errors`.** All 6 tests fail:
- `input_must_be_a_fe_file`: `build prog` exits 0, writing the executable over `prog`;
- `build_refuses_to_overwrite_the_input`: exit 0;
- `unwritable_output_is_an_error_not_an_ice`: exit 101, an internal compiler error from the C compiler failing to write `out`;
- `missing_c_compiler_is_an_error_not_an_ice`: the old wording ``could not run C compiler``;
- `failing_c_compiler_is_named_in_the_ice`: the old ICE text, without the compiler's name or the note;
- `deeply_nested_expressions_do_not_overflow_the_stack`: `ferro` dies with `thread 'main' has overflowed its stack`, and the exit code is `None`.

**`fail_tests`.** Only `move_locations.fe` fails: `expected [E0301 @ 17:19, E0301 @ 22:18, ..., E0301 @ 59:19], got [E0301 @ 17:5, E0301 @ 22:13, ..., E0301 @ 37:13, ..., E0301 @ 59:13]`. The `println`, call-argument, `vec[...]` and string `+` uses are labelled at the statement, call or literal. The three `hint_*.fe` files already pass, because their codes and columns are unchanged.

**The full harness.** The process aborts with SIGABRT (`has overflowed its stack`) when a run pass compiles `deep_expressions.fe` on a 2 MiB worker thread, so no summary is printed. The `cli` tests and all other crates still pass.

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_sema/src/hints.rs` is new. The diffs to `pretty.rs` and `drops.rs` only update unit-test expectations for the new temporaries (`_4 = move _2; take(move _4)`). The new unit tests are the sema tests `mismatch_hints`, `similar_name_hints` and `method_named_as_a_field_hints`, the `hints.rs` tests `edit_distances` and `similar_names`, and the borrowck test `labels_point_at_the_operands`.

Modify `crates/ferro_borrowck/src/check.rs`:

```diff
diff --git a/crates/ferro_borrowck/src/check.rs b/crates/ferro_borrowck/src/check.rs
index bbe0fb9..5224b00 100644
--- a/crates/ferro_borrowck/src/check.rs
+++ b/crates/ferro_borrowck/src/check.rs
@@ -194,6 +194,39 @@ mod tests {
         );
     }
 
+    /// The text under each label of the errors for `main_errors(body)`.
+    fn labelled_text(body: &str) -> Vec<String> {
+        let (file, fir) = lower(&format!("{PRELUDE}fn main() {{\n{body}\n}}"));
+        let mut diags = Diagnostics::new();
+        check(&fir, &mut diags);
+        diags
+            .iter()
+            .flat_map(|d| &d.labels)
+            .map(|l| file.text[l.span.lo as usize..l.span.hi as usize].to_string())
+            .collect()
+    }
+
+    #[test]
+    fn labels_point_at_the_operands() {
+        // Not at the call, the literal or the statement around them.
+        assert_eq!(
+            labelled_text("let p = P { x: 1 }\ntake(p)\nprintln(\"{}\", p.x)"),
+            ["p.x", "p"]
+        );
+        assert_eq!(
+            labelled_text("let p = P { x: 1 }\nlet q = p\nlet t = (1, p)"),
+            ["p", "p"]
+        );
+        assert_eq!(
+            labelled_text("let p = P { x: 1 }\ntake(p)\nif p.x > 0 {}"),
+            ["p.x", "p"]
+        );
+        assert_eq!(
+            labelled_text("let p = P { x: 1 }\ntake(p)\nlet b = p.x == 1 && true"),
+            ["p.x", "p"]
+        );
+    }
+
     #[test]
     fn patterns_consume_the_scrutinee() {
         let src = "type E enum { A(p: P), B }
```

Modify `crates/ferro_borrowck/src/drops.rs`:

```diff
diff --git a/crates/ferro_borrowck/src/drops.rs b/crates/ferro_borrowck/src/drops.rs
index 0064ee1..dae17bf 100644
--- a/crates/ferro_borrowck/src/drops.rs
+++ b/crates/ferro_borrowck/src/drops.rs
@@ -243,9 +243,11 @@ fn main() {}";
 fn f(_1: Box[i64]) -> Box[i64] {
     let _2: Box[i64] // b
     let _3: ()
+    let _4: Box[i64]
   bb0:
     _2 = box_new(1)
-    _3 = take(move _2) -> bb1
+    _4 = move _2
+    _3 = take(move _4) -> bb1
   bb1:
     _0 = move _1
     return
@@ -268,21 +270,23 @@ fn main() {}";
         let expected = "\
 fn f(_1: bool) -> () {
     let _2: Box[i64] // a
-    let _3: bool
+    let _3: Box[i64]
+    let _4: bool
   bb0:
-    _3 = false
+    _4 = false
     _2 = box_new(1)
-    _3 = true
+    _4 = true
     branch _1 -> bb1, bb2
   bb1:
-    _3 = false
-    _0 = take(move _2) -> bb4
+    _3 = move _2
+    _4 = false
+    _0 = take(move _3) -> bb4
   bb2:
     _0 = ()
     goto bb3
   bb3:
-    drop _2 if _3
-    _3 = false
+    drop _2 if _4
+    _4 = false
     return
   bb4:
     goto bb3
@@ -313,6 +317,8 @@ fn f(_1: Option[i64]) -> Option[i64] {
     let _8: i64
     let _9: i64
     let _10: i64
+    let _11: i64
+    let _12: i64
   bb0:
     _2 = box_new(1)
     _4 = move _1
@@ -324,8 +330,10 @@ fn f(_1: Option[i64]) -> Option[i64] {
     consume _4
     _7 = box_new(2)
     _10 = _3
-    _9 = _10 + (*_2)
-    _8 = _9 + (*_7)
+    _11 = (*_2)
+    _9 = _10 + _11
+    _12 = (*_7)
+    _8 = _9 + _12
     _0 = Option[i64].Some(_8)
     drop _7
     drop _2
@@ -355,15 +363,17 @@ fn main() {}";
 fn f() -> (String, i64) {
     let _1: String // a
     let _2: String // b
-    let _3: String
+    let _3: &String
     let _4: String
+    let _5: String
   bb0:
     _1 = \"x\"
-    _3 = \"y\"
-    _2 = _1 + _3
-    drop _3
-    _4 = move _2
-    _0 = (String, i64) { move _4, 1 }
+    _3 = &_1
+    _4 = \"y\"
+    _2 = (*_3) + _4
+    drop _4
+    _5 = move _2
+    _0 = (String, i64) { move _5, 1 }
     drop _1
     return
 }
@@ -472,11 +482,11 @@ fn f(c: bool) {
 fn main() {}";
         let got = elaborated(src, 2);
         assert!(
-            got.contains("_2 = make() -> bb1\n  bb1:\n    _6 = true\n"),
+            got.contains("_2 = make() -> bb1\n  bb1:\n    _7 = true\n"),
             "{got}"
         );
         assert!(
-            got.contains("drop _2 if _6\n    _6 = false\n    _2 = move _5\n    _6 = true\n"),
+            got.contains("drop _2 if _7\n    _7 = false\n    _2 = move _6\n    _7 = true\n"),
             "{got}"
         );
         // After the loop, `a` always holds a value.
```

Modify `crates/ferro_borrowck/src/init.rs`:

```diff
diff --git a/crates/ferro_borrowck/src/init.rs b/crates/ferro_borrowck/src/init.rs
index 79b402f..451451f 100644
--- a/crates/ferro_borrowck/src/init.rs
+++ b/crates/ferro_borrowck/src/init.rs
@@ -195,8 +195,10 @@ impl InitState {
 }
 
 /// The span to blame for the effects of a terminator: the call for a call.
-/// Other terminators only read Copy values, so they never report errors
-/// or record moves.
+/// Lowering reads every operand inside a local that can be moved into a
+/// temporary first, with the operand's own span, so a call only blames
+/// itself for arguments it computed. Other terminators only read Copy
+/// locals, so they never report errors or record moves.
 pub fn terminator_span(t: &Terminator) -> Span {
     match t {
         Terminator::Call { span, .. } => *span,
```

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index ffbf906..5e5f9cd 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -56,6 +56,30 @@ fn stage<T>(name: &'static str, timings: &mut Timings, f: impl FnOnce() -> T) ->
     result
 }
 
+/// Stack size of the thread the compiler runs on. Every stage up to
+/// lowering recurses over the syntax tree, so a deeply nested expression
+/// (a generated `1 + 1 + ...` with thousands of terms) needs far more
+/// than the 8 MiB of a main thread or the 2 MiB of a spawned one. The
+/// memory is only reserved until the recursion reaches it.
+pub const COMPILER_STACK_SIZE: usize = 256 * 1024 * 1024;
+
+/// Runs `f` on a new thread with a `COMPILER_STACK_SIZE` stack and
+/// returns its result. A panic in `f` (an internal compiler error)
+/// continues on the calling thread; the `ferro` binary's panic hook has
+/// already reported it by then, with the stage the compiler thread was in.
+fn on_compiler_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
+    std::thread::scope(|scope| {
+        let compiler = std::thread::Builder::new()
+            .name("ferro".to_string())
+            .stack_size(COMPILER_STACK_SIZE)
+            .spawn_scoped(scope, f)
+            .expect("cannot start the compiler thread");
+        compiler
+            .join()
+            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
+    })
+}
+
 pub struct Frontend {
     pub module: Module,
     pub interner: Interner,
@@ -70,6 +94,11 @@ pub struct Frontend {
 /// reject a program. Returns all diagnostics, warnings included, if any
 /// error was reported.
 pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<Diagnostic>> {
+    on_compiler_stack(|| check_here(file, timings))
+}
+
+/// `check`, on the current thread.
+fn check_here(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<Diagnostic>> {
     let mut diags = Diagnostics::new();
     let mut interner = Interner::new();
     let module = stage("parse", timings, || {
@@ -170,10 +199,12 @@ pub struct BuildOptions {
 pub enum BuildError {
     /// The program has errors; render them with `render_diagnostics`.
     Compile(Vec<Diagnostic>),
-    /// The C compiler could not be started or the build directory failed.
+    /// The output can't be written, the C compiler could not be started
+    /// or the build directory failed: a problem with the environment.
     Io(String),
-    /// The C compiler rejected our output: a compiler bug.
-    CcFailed(String),
+    /// The C compiler `cc` rejected our output, printing `stderr`: a
+    /// compiler bug, unless `cc` is an unusual compiler.
+    CcFailed { cc: String, stderr: String },
 }
 
 fn on_path(program: &str) -> bool {
@@ -207,6 +238,29 @@ pub fn temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
     Ok(dir)
 }
 
+/// An error if the executable can't be written to `out` because it is a
+/// directory or its directory doesn't exist. Checked before running the C
+/// compiler, which would fail on it as if the generated C were wrong.
+fn check_output_path(out: &Path) -> Result<(), BuildError> {
+    let cannot_write =
+        |reason: String| BuildError::Io(format!("cannot write `{}`: {reason}", out.display()));
+    if out.is_dir() {
+        return Err(cannot_write("it is a directory".to_string()));
+    }
+    let dir = match out.parent() {
+        Some(dir) if !dir.as_os_str().is_empty() => dir,
+        _ => Path::new("."),
+    };
+    match std::fs::metadata(dir) {
+        Ok(meta) if meta.is_dir() => Ok(()),
+        Ok(_) => Err(cannot_write(format!(
+            "`{}` is not a directory",
+            dir.display()
+        ))),
+        Err(e) => Err(cannot_write(e.to_string())),
+    }
+}
+
 /// Compile `file` to a native executable at `out`. Returns the warnings.
 pub fn build_executable(
     file: &SourceFile,
@@ -216,6 +270,7 @@ pub fn build_executable(
 ) -> Result<Vec<Diagnostic>, BuildError> {
     let Compiled { c, warnings } =
         compile_to_c(file, opts.release, timings).map_err(BuildError::Compile)?;
+    check_output_path(out)?;
     let io = |e: std::io::Error| BuildError::Io(e.to_string());
     let dir = temp_dir("ferro-build").map_err(io)?;
     let c_path = dir.join("main.c");
@@ -247,11 +302,12 @@ pub fn build_executable(
     let result = stage("cc", timings, || cmd.output());
     let _ = std::fs::remove_dir_all(&dir);
     let output =
-        result.map_err(|e| BuildError::Io(format!("could not run C compiler `{cc}`: {e}")))?;
+        result.map_err(|e| BuildError::Io(format!("could not run the C compiler `{cc}`: {e}")))?;
     if !output.status.success() {
-        return Err(BuildError::CcFailed(
-            String::from_utf8_lossy(&output.stderr).into_owned(),
-        ));
+        return Err(BuildError::CcFailed {
+            cc,
+            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
+        });
     }
     Ok(warnings)
 }
```

Modify `crates/ferro_driver/src/main.rs`:

```diff
diff --git a/crates/ferro_driver/src/main.rs b/crates/ferro_driver/src/main.rs
index da07cad..bd6f1c7 100644
--- a/crates/ferro_driver/src/main.rs
+++ b/crates/ferro_driver/src/main.rs
@@ -102,6 +102,12 @@ fn parse_args() -> Result<Args, String> {
         }
     }
     args.file = file.ok_or("missing input file")?;
+    if args.file.extension().is_none_or(|e| e != "fe") {
+        return Err(format!(
+            "`{}` is not a Ferro source file (expected a `.fe` extension)",
+            args.file.display()
+        ));
+    }
     Ok(args)
 }
 
@@ -180,6 +186,10 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
         cc: args.cc.clone(),
     };
     let (out, temp) = match (&args.command[..], &args.out) {
+        ("build", Some(o)) if is_same_file(o, &args.file) => {
+            eprintln!("error: the output path `{}` is the input file", o.display());
+            return ExitCode::from(1);
+        }
         ("build", Some(o)) => (o.clone(), None),
         ("build", None) => (PathBuf::from(stem), None),
         _ => match ferro_driver::temp_dir("ferro-run") {
@@ -204,8 +214,18 @@ fn run(args: &Args, file: &SourceFile, stem: &str, timings: &mut Timings) -> Exi
             eprintln!("error: {e}");
             ExitCode::from(1)
         }
-        Err(BuildError::CcFailed(stderr)) => {
-            eprintln!("internal compiler error in cc: the generated C failed to compile\n{stderr}");
+        Err(BuildError::CcFailed { cc, stderr }) => {
+            let stderr = match stderr.trim() {
+                "" => "(the C compiler printed nothing)",
+                text => text,
+            };
+            eprintln!(
+                "internal compiler error in cc: the generated C failed to compile with `{cc}`\n{stderr}"
+            );
+            eprintln!(
+                "note: if `--cc` or `$CC` names an unusual C compiler, that may be the cause; \
+                 otherwise this is a bug in ferro"
+            );
             ExitCode::from(101)
         }
     };
@@ -224,6 +244,14 @@ fn render(diags: &[Diagnostic], file: &SourceFile, color: bool) -> String {
     }
 }
 
+/// True if `out` is an existing file that is the file `input`.
+fn is_same_file(out: &Path, input: &Path) -> bool {
+    match (out.canonicalize(), input.canonicalize()) {
+        (Ok(a), Ok(b)) => a == b,
+        _ => false,
+    }
+}
+
 /// Prints warnings from a successful compile to stderr.
 fn warn(warnings: &[Diagnostic], file: &SourceFile, color: bool) {
     if warnings.is_empty() {
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 4626f75..5973f09 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -267,7 +267,7 @@ impl<'a> FnLowerer<'a> {
     /// a guard, which is Copy.
     fn scoped_operand(&mut self, e: ExprId) -> Operand {
         self.push_scope(ScopeKind::Temps);
-        let mut op = self.operand(e);
+        let mut op = self.spanned_operand(e);
         let has_drops = !self.scopes.last().unwrap().locals.is_empty();
         if has_drops && let Operand::Copy(_) = op {
             // The place may be inside a temporary about to be dropped.
@@ -463,6 +463,32 @@ impl<'a> FnLowerer<'a> {
         }
     }
 
+    /// True if `place` is part of a local that can be moved: one whose
+    /// type isn't Copy (`s`, `c.name`, `c.age`).
+    fn in_movable_local(&self, place: &Place) -> bool {
+        !self.t.tcx.is_copy(self.locals[place.local.0 as usize].ty)
+    }
+
+    /// Like `operand`, but a place in a local that can be moved is read
+    /// into a temporary first, with `e`'s span. A call, aggregate or
+    /// branch that read the place itself would be the only statement
+    /// using the local, so E0301 for a moved local would point at the
+    /// whole call (`take(c)`) instead of at the operand (`c`).
+    fn spanned_operand(&mut self, e: ExprId) -> Operand {
+        let op = self.operand(e);
+        match &op {
+            Operand::Copy(p) | Operand::Move(p)
+                if self.is_place_expr(e) && self.in_movable_local(p) =>
+            {
+                let ty = self.t.ty(e);
+                let tmp = self.temp(ty);
+                self.assign(&tmp, Rvalue::Use(op), self.m.expr(e).span);
+                self.read(tmp, ty)
+            }
+            _ => op,
+        }
+    }
+
     /// Like `operand`, but copies places into a temporary so the value is
     /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
     fn stable_operand(&mut self, e: ExprId) -> Operand {
@@ -478,8 +504,9 @@ impl<'a> FnLowerer<'a> {
     }
 
     /// Lowers a list of operands left to right; all but the last are
-    /// stable. A call argument that sema converts to another reference
-    /// type is passed as a reborrow (see `reborrow`).
+    /// stable, and the last is spanned. A call argument that sema
+    /// converts to another reference type is passed as a reborrow (see
+    /// `reborrow`).
     fn operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
         let n = es.len();
         es.iter()
@@ -490,7 +517,7 @@ impl<'a> FnLowerer<'a> {
                 } else if i + 1 < n {
                     self.stable_operand(e)
                 } else {
-                    self.operand(e)
+                    self.spanned_operand(e)
                 }
             })
             .collect()
@@ -522,7 +549,9 @@ impl<'a> FnLowerer<'a> {
     /// and `!=`. Copy values are read as for `operands`, and other values
     /// are read where they are, without moving. An element of a vector is
     /// borrowed right away, so that a bad index panics at the indexing
-    /// expression, before the later operands are evaluated.
+    /// expression, before the later operands are evaluated; so is a
+    /// place in a local that can be moved, so that E0301 points at the
+    /// operand (see `spanned_operand`).
     fn borrowed_operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
         let n = es.len();
         es.iter()
@@ -532,11 +561,12 @@ impl<'a> FnLowerer<'a> {
                 if !self.t.tcx.is_copy(ty) {
                     let place = self.place_of(e);
                     let ref_ty = self.t.tcx.lookup(&TyKind::Ref(false, ty));
+                    let borrow = place.index_locals().next().is_some()
+                        || (self.is_place_expr(e) && self.in_movable_local(&place));
                     match ref_ty {
-                        Some(ref_ty) if place.index_locals().next().is_some() => {
-                            let span = self.place_span(&place, e, self.m.expr(e).span);
+                        Some(ref_ty) if borrow => {
                             let r = self.temp(ref_ty);
-                            self.assign(&r, Rvalue::Ref(false, place), span);
+                            self.assign(&r, Rvalue::Ref(false, place), self.m.expr(e).span);
                             Operand::Copy(r.project(Proj::Deref))
                         }
                         _ => Operand::Copy(place),
@@ -544,7 +574,7 @@ impl<'a> FnLowerer<'a> {
                 } else if i + 1 < n {
                     self.stable_operand(e)
                 } else {
-                    self.operand(e)
+                    self.spanned_operand(e)
                 }
             })
             .collect()
@@ -842,7 +872,7 @@ impl<'a> FnLowerer<'a> {
     /// `a && b` (is_and) or `a || b`, evaluating `b` only when needed.
     fn short_circuit(&mut self, dest: &Place, a: ExprId, b: ExprId, is_and: bool) {
         let span = self.m.expr(b).span;
-        let cond = self.operand(a);
+        let cond = self.spanned_operand(a);
         let rhs_bb = self.new_block();
         let short_bb = self.new_block();
         let join = self.new_block();
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index db8fc7e..a73d928 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -510,27 +510,31 @@ fn main() {}";
         let expected = "\
 fn f(_1: P, _2: (P, i64)) -> P {
     let _3: ()
-    let _4: P // q
-    let _5: ()
-    let _6: P // a
-    let _7: bool
+    let _4: &P
+    let _5: P // q
+    let _6: ()
+    let _7: P
+    let _8: P // a
+    let _9: bool
   bb0:
-    _3 = println[1 pieces](_1) -> bb1
+    _4 = &_1
+    _3 = println[1 pieces]((*_4)) -> bb1
   bb1:
-    _4 = clone(_1)
-    _5 = take(move _1) -> bb2
+    _5 = clone(_1)
+    _7 = move _1
+    _6 = take(move _7) -> bb2
   bb2:
-    _6 = _2.0
-    _7 = _2.1 == 1
-    branch _7 -> bb5, bb4
+    _8 = _2.0
+    _9 = _2.1 == 1
+    branch _9 -> bb5, bb4
   bb3:
     return
   bb4:
-    _0 = move _4
+    _0 = move _5
     goto bb3
   bb5:
     consume _2
-    _0 = move _6
+    _0 = move _8
     goto bb3
   bb6:
     unreachable
@@ -730,8 +734,8 @@ fn g(_1: Option[Box[i64]], _2: Box[i64]) -> Box[i64] {
     #[test]
     fn strings() {
         // Literals make new strings. Methods and `+=` are runtime calls
-        // with the receiver borrowed; `+` and `==` read their operands
-        // where they are, so `t` isn't moved.
+        // with the receiver borrowed; `+` and `==` borrow their operands,
+        // so `t` isn't moved.
         let got = pretty(
             "fn f(s: &mut String, t: String) -> bool {\n  s.push('a')\n  *s += t\n  let u = \"hi\" + t\n  u.len() > 1 && u == \"x\"\n}\nfn main() {}",
             0,
@@ -745,10 +749,12 @@ fn f(_1: &mut String, _2: String) -> bool {
     let _7: ()
     let _8: String // u
     let _9: String
-    let _10: bool
-    let _11: i64
-    let _12: &String
-    let _13: String
+    let _10: &String
+    let _11: bool
+    let _12: i64
+    let _13: &String
+    let _14: &String
+    let _15: String
   bb0:
     _3 = String.push(_1, 'a') -> bb1
   bb1:
@@ -758,17 +764,19 @@ fn f(_1: &mut String, _2: String) -> bool {
   bb2:
     _4 = ()
     _9 = \"hi\"
-    _8 = _9 + _2
+    _10 = &_2
+    _8 = _9 + (*_10)
     drop _9
-    _12 = &_8
-    _11 = String.len(_12) -> bb3
+    _13 = &_8
+    _12 = String.len(_13) -> bb3
   bb3:
-    _10 = _11 > 1
-    branch _10 -> bb4, bb5
+    _11 = _12 > 1
+    branch _11 -> bb4, bb5
   bb4:
-    _13 = \"x\"
-    _0 = _8 == _13
-    drop _13
+    _14 = &_8
+    _15 = \"x\"
+    _0 = (*_14) == _15
+    drop _15
     goto bb6
   bb5:
     _0 = false
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 1cd4912..a734190 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -216,7 +216,8 @@ impl Checker<'_> {
             Some(ty) => ty,
             None => {
                 let msg = format!("cannot find type `{}` in this scope", self.name(sym));
-                self.err(Diagnostic::error("E0204", msg).primary(span, "not found"));
+                let d = Diagnostic::error("E0204", msg).primary(span, "not found");
+                self.err(self.similar_name_hint(d, sym, self.type_names()));
                 Ty::ERROR
             }
         }
@@ -413,7 +414,8 @@ impl Checker<'_> {
                 } else {
                     ("E0204", format!("cannot find type `{name}` in this scope"))
                 };
-                self.err(Diagnostic::error(code, msg).primary(imp.ty.span, ""));
+                let d = Diagnostic::error(code, msg).primary(imp.ty.span, "");
+                self.err(self.similar_name_hint(d, imp.ty.sym, self.type_names()));
                 Ty::ERROR
             }
         };
@@ -576,16 +578,35 @@ impl Checker<'_> {
     /// Checks that a value of type `found` can be used where `expected` is
     /// required, reporting E0202 if not. `Never` and `Error` fit anywhere.
     pub(crate) fn coerce(&mut self, found: Ty, expected: Ty, span: Span) -> bool {
-        if found == expected || matches!(found, Ty::NEVER | Ty::ERROR) || expected == Ty::ERROR {
+        if fits(found, expected) {
             return true;
         }
+        self.mismatch(found, expected, span, None);
+        false
+    }
+
+    /// `coerce` for the expression `e`, with a hint when there is a
+    /// mechanical fix (see `mismatch_hint`).
+    pub(crate) fn coerce_expr(&mut self, e: ExprId, found: Ty, expected: Ty) -> bool {
+        if fits(found, expected) {
+            return true;
+        }
+        let hint = self.mismatch_hint(e, found, expected);
+        self.mismatch(found, expected, self.span(e), hint);
+        false
+    }
+
+    fn mismatch(&mut self, found: Ty, expected: Ty, span: Span, hint: Option<String>) {
         let msg = format!(
             "expected `{}`, found `{}`",
             self.ty_name(expected),
             self.ty_name(found)
         );
-        self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
-        false
+        let d = Diagnostic::error("E0202", "mismatched types").primary(span, msg);
+        self.err(match hint {
+            Some(hint) => d.hint(hint),
+            None => d,
+        });
     }
 
     /// Joins two branch/break types. `Never` and `Error` are absorbed by the
@@ -662,6 +683,12 @@ impl Checker<'_> {
 
 /// True for the names of built-in types: the scalars, `String`, `Box`,
 /// `Vec`, `Option` and `Result`.
+/// Whether a value of type `found` can be used where `expected` is
+/// required: `Never` and `Error` fit anywhere.
+fn fits(found: Ty, expected: Ty) -> bool {
+    found == expected || matches!(found, Ty::NEVER | Ty::ERROR) || expected == Ty::ERROR
+}
+
 pub(crate) fn is_builtin_type_name(name: &str) -> bool {
     plain_builtin_type(name).is_some() || Generic::named(name).is_some()
 }
@@ -2031,6 +2058,105 @@ fn main() {}",
         );
     }
 
+    #[test]
+    fn mismatch_hints() {
+        let with = |body: &str| {
+            hints(&format!(
+                "type P struct {{ x: int }}\nfn look(p: &P) {{}}\nfn grow(p: &mut P) {{}}\nfn wide(n: i64) {{}}\nfn mk() -> P {{ P {{ x: 1 }} }}\nfn main() {{\n{body}\n}}"
+            ))
+        };
+        // A value where a reference is expected: borrow it.
+        assert_eq!(with("let p = P { x: 1 }\nlook(p)"), ["borrow it: `&p`"]);
+        assert_eq!(with("var p = P { x: 1 }\ngrow(p)"), ["borrow it: `&mut p`"]);
+        assert_eq!(with("look(mk())"), ["borrow it with `&`"]);
+        // Between numeric types: convert.
+        assert_eq!(
+            with("let a: i32 = 1\nlet b: i64 = a"),
+            ["convert it: `a.as_i64()`"]
+        );
+        assert_eq!(
+            with("let p = (1.5, 2)\nwide(p.0)"),
+            ["convert it: `p.0.as_i64()`"]
+        );
+        assert_eq!(
+            with("let a: u8 = 1\nwide(a + 1)"),
+            ["convert it with `.as_i64()`"]
+        );
+        assert_eq!(
+            with("let a: f32 = 1.0\nlet b: f64 = 2.0\nlet c = b + a"),
+            ["convert it: `a.as_f64()`"]
+        );
+        // An integer literal where a float is expected.
+        assert_eq!(
+            with("let y: f64 = 1"),
+            ["write it as a float literal: `1.0`"]
+        );
+        assert_eq!(
+            with("let y: f32 = -20"),
+            ["write it as a float literal: `-20.0`"]
+        );
+        assert_eq!(
+            with("let y = 2.5\nlet z = y * 2"),
+            ["write it as a float literal: `2.0`"]
+        );
+        // No mechanical fix: no hint.
+        assert!(with("let y: i32 = 1.5").is_empty());
+        assert!(with("let y: bool = 1").is_empty());
+        assert!(with("let y: String = 1").is_empty());
+    }
+
+    #[test]
+    fn similar_name_hints() {
+        let src = |body: &str| {
+            format!(
+                "type Point struct {{ alpha: int }}\ntype Shape enum {{ Circle, Square }}\nimpl Point {{\n fn length(&self) -> int {{ self.alpha }}\n fn origin() -> Point {{ Point {{ alpha: 0 }} }}\n}}\nfn main() {{\nlet count = 1\nlet p = Point {{ alpha: 1 }}\nlet v = vec[1]\nlet s = \"s\"\nlet o = Some(1)\n{body}\n}}"
+            )
+        };
+        let similar = |body: &str| hints(&src(body)).into_iter().next().unwrap_or_default();
+        let exists = |name: &str| format!("a similar name exists: `{name}`");
+        // Variables, functions, types, fields, methods and variants.
+        assert_eq!(similar("let _ = cont + 1"), exists("count"));
+        assert_eq!(similar("printn(\"x\")"), exists("print"));
+        assert_eq!(similar("let _: Pointt = p"), exists("Point"));
+        assert_eq!(similar("let _: Strin = s"), exists("String"));
+        assert_eq!(similar("let _ = Pont { alpha: 1 }"), exists("Point"));
+        assert_eq!(similar("let _ = p.alpah"), exists("alpha"));
+        assert_eq!(similar("let _ = Point { alpah: 1 }"), exists("alpha"));
+        assert_eq!(similar("let Point { alpah } = p"), exists("alpha"));
+        assert_eq!(similar("let _ = p.lenght()"), exists("length"));
+        assert_eq!(similar("let _ = Point.orgin()"), exists("origin"));
+        assert_eq!(similar("let _ = Shape.Circel"), exists("Circle"));
+        assert_eq!(
+            similar("match Shape.Circle { Shape.Circel => {}\n _ => {} }"),
+            exists("Circle")
+        );
+        assert_eq!(similar("v.pusj(2)"), exists("push"));
+        assert_eq!(similar("let _ = s.trm()"), exists("trim"));
+        assert_eq!(similar("let _ = o.unwrp()"), exists("unwrap"));
+        // Too different, or too short to tell.
+        assert_eq!(similar("let _ = total + 1"), "");
+        assert_eq!(similar("let _ = cn + 1"), "");
+    }
+
+    #[test]
+    fn method_named_as_a_field_hints() {
+        let h = hints(
+            "type P struct { x: int }\nimpl P {\n fn area(&self) -> int { 1 }\n fn scale(&mut self, k: int) {}\n}\nfn main() {\nlet p = P { x: 1 }\nlet v = vec[1]\nlet s = \"s\"\nlet a = p.area\nlet b = p.scale\nlet c = v.len\nlet d = s.push_str\nlet e = Some(1).unwrap\nlet f = p.clone\nlet n = 1\nlet g = n.as_f64\nlet h = p.as_f64\n}",
+        );
+        assert_eq!(
+            h,
+            [
+                "`area` is a method; call it: `p.area()`",
+                "`scale` is a method; call it: `p.scale(..)`",
+                "`len` is a method; call it: `v.len()`",
+                "`push_str` is a method; call it: `s.push_str(..)`",
+                "`unwrap` is a method; call it: `unwrap()`",
+                "`clone` is a method; call it: `p.clone()`",
+                "`as_f64` is a method; call it: `n.as_f64()`",
+            ]
+        );
+    }
+
     #[test]
     fn primary_labels_are_not_empty() {
         let src = "type S enum { C(r: f64), E }\ntype P struct { x: int, y: int }\nfn main() {\n let _ = S { r: 1.0 }\n let _ = S.C\n let _ = S.E()\n let _ = P { x: 1 }\n let P { x } = P { x: 1, y: 2 }\n let _ = match S.E { C(a, b) => 1, _ => 2 }\n}";
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index 3e413f0..70d8af5 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -57,8 +57,7 @@ impl Checker<'_> {
     /// Checks `e`, then requires its type to be `expected` (E0202).
     pub(crate) fn expect(&mut self, e: ExprId, expected: Ty) -> Ty {
         let ty = self.expr_with(e, Some(expected));
-        let span = self.span(e);
-        self.coerce(ty, expected, span);
+        self.coerce_expr(e, ty, expected);
         ty
     }
 
@@ -148,7 +147,9 @@ impl Checker<'_> {
                     self.name(name.sym),
                     self.ty_name(base_ty)
                 );
-                self.err(Diagnostic::error("E0224", msg).primary(name.span, "unknown field"));
+                let d = Diagnostic::error("E0224", msg).primary(name.span, "unknown field");
+                let d = self.unknown_field_hint(d, *base, base_ty, name.sym);
+                self.err(d);
                 Ty::ERROR
             }
             ExprKind::StructLit(name, fields) => self.struct_lit(e, *name, fields),
@@ -417,12 +418,24 @@ impl Checker<'_> {
                 result
             }
             Eq | Ne | Lt | Le | Gt | Ge => {
-                self.same_type_operands(e, op, a, b, None);
+                let ty = self.same_type_operands(e, op, a, b, None);
+                self.intern_string_ref(ty);
                 Ty::BOOL
             }
-            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor => self
-                .same_type_operands(e, op, a, b, expected)
-                .unwrap_or(Ty::ERROR),
+            Add | Sub | Mul | Div | Rem | BitAnd | BitOr | BitXor => {
+                let ty = self.same_type_operands(e, op, a, b, expected);
+                self.intern_string_ref(ty);
+                ty.unwrap_or(Ty::ERROR)
+            }
+        }
+    }
+
+    /// Lowering borrows the string operands of `+`, `==` and `!=` where
+    /// they are, as it does `print` arguments: that needs the type
+    /// `&String`.
+    fn intern_string_ref(&mut self, operand_ty: Option<Ty>) {
+        if operand_ty == Some(Ty::STRING) {
+            self.t.tcx.intern(TyKind::Ref(false, Ty::STRING));
         }
     }
 
@@ -659,7 +672,8 @@ impl Checker<'_> {
                 self.expr(f.value);
             }
             let msg = format!("cannot find struct `{}` in this scope", self.name(name.sym));
-            self.err(Diagnostic::error("E0204", msg).primary(name.span, "not found"));
+            let d = Diagnostic::error("E0204", msg).primary(name.span, "not found");
+            self.err(self.similar_name_hint(d, name.sym, self.type_names()));
             return Ty::ERROR;
         };
         let def = self.t.tcx.adt_of(ty).unwrap().1.clone();
@@ -691,7 +705,8 @@ impl Checker<'_> {
                     def.name,
                     self.name(f.name.sym)
                 );
-                self.err(Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field"));
+                let d = Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field");
+                self.err(self.similar_name_hint(d, f.name.sym, self.field_names(ty)));
                 continue;
             };
             if let Some(&(_, first)) = seen.iter().find(|(s, _)| *s == f.name.sym) {
@@ -812,6 +827,7 @@ impl Checker<'_> {
             None => {
                 let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                 let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
+                let d = self.similar_name_hint(d, sym, self.local_names());
                 let d = self.variant_hint(d, sym);
                 let d = self.std_hint(d, sym);
                 self.err(d);
@@ -850,6 +866,7 @@ impl Checker<'_> {
                 self.check_args_only(args);
                 let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                 let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
+                let d = self.similar_name_hint(d, sym, self.fn_names());
                 let d = self.variant_hint(d, sym);
                 let d = self.std_hint(d, sym);
                 self.err(d);
@@ -928,8 +945,7 @@ impl Checker<'_> {
             );
             return ty;
         }
-        let span = self.span(a);
-        self.coerce(ty, param, span);
+        self.coerce_expr(a, ty, param);
         ty
     }
 
@@ -1005,7 +1021,8 @@ impl Checker<'_> {
             if let Some(args) = args {
                 self.check_args_only(args);
             }
-            self.err(Diagnostic::error("E0234", msg).primary(name.span, "unknown variant"));
+            let d = Diagnostic::error("E0234", msg).primary(name.span, "unknown variant");
+            self.err(self.similar_name_hint(d, name.sym, self.variant_names(owner)));
             return Ty::ERROR;
         };
         self.variant_ctor(e, owner, vi as u32, args, name.span)
@@ -1174,7 +1191,8 @@ impl Checker<'_> {
             "no method named `{method}` found for type `{}`",
             self.ty_name(recv_ty)
         );
-        self.err(Diagnostic::error("E0225", msg).primary(name.span, "method not found"));
+        let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
+        self.err(self.similar_name_hint(d, name.sym, self.user_method_names(self_ty, true)));
         Ty::ERROR
     }
 
@@ -1417,7 +1435,8 @@ impl Checker<'_> {
                 "no associated function named `{method}` found for type `{}`",
                 self.ty_name(owner)
             );
-            self.err(Diagnostic::error("E0225", msg).primary(name.span, "not found"));
+            let d = Diagnostic::error("E0225", msg).primary(name.span, "not found");
+            self.err(self.similar_name_hint(d, name.sym, self.user_method_names(owner, false)));
             return Ty::ERROR;
         };
         let info = self.t.fn_info(id).clone();
@@ -1500,7 +1519,7 @@ impl Checker<'_> {
 
     /// The conversions `x.as_T()` allows (the same set as Rust's `as`
     /// between primitive types).
-    fn can_convert(&self, from: Ty, to: Ty) -> bool {
+    pub(crate) fn can_convert(&self, from: Ty, to: Ty) -> bool {
         let numeric = |k: &TyKind| matches!(k, TyKind::Int(_) | TyKind::Float(_));
         match (self.t.tcx.kind(from), self.t.tcx.kind(to)) {
             (TyKind::Never, _) => true,
```

Create `crates/ferro_sema/src/hints.rs`:

```rust
//! Hints for mechanical fixes (spec §4): a similar name for one that isn't
//! found, `&x` for a value passed where a reference is wanted, a
//! conversion between numeric types, a float literal for an integer one,
//! and the parentheses of a method named like a field.

use ferro_diag::Diagnostic;
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{BuiltinEnum, StringMethod, Ty, TyKind, VecMethod};

/// The built-in types, by name, as candidates for a misspelt type.
const BUILTIN_TYPES: [&str; 19] = [
    "int", "uint", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64", "bool",
    "char", "String", "Vec", "Box", "Option", "Result",
];

/// The functions every program can call.
const BUILTIN_FNS: [&str; 6] = [
    "print",
    "println",
    "eprintln",
    "panic",
    "read_line",
    "read_file",
];

/// The number of single-character insertions, deletions and
/// substitutions that turn `a` into `b` (Levenshtein distance, on chars).
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    // `row[j]`: the distance between the prefix of `a` seen so far and
    // the first `j` chars of `b`.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let substitute = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// The candidate closest to `name`, if `name` is longer than 2 characters
/// and the candidate is at most 2 edits away, and fewer edits than it has
/// characters (`s` is not a misspelling of `std`). Ties go to the
/// candidate that sorts first, so the choice doesn't depend on hash order.
pub(crate) fn similar_name<'c>(
    name: &str,
    candidates: impl IntoIterator<Item = &'c str>,
) -> Option<&'c str> {
    if name.chars().count() <= 2 {
        return None;
    }
    candidates
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (edit_distance(name, c), c))
        .filter(|(d, c)| *d <= 2 && *d < c.chars().count())
        .min()
        .map(|(_, c)| c)
}

impl Checker<'_> {
    /// `d` with the hint "a similar name exists" if one of `candidates`
    /// is close to `name`.
    pub(crate) fn similar_name_hint<'c>(
        &self,
        d: Diagnostic,
        name: Symbol,
        candidates: impl IntoIterator<Item = &'c str>,
    ) -> Diagnostic {
        match similar_name(self.name(name), candidates) {
            Some(similar) => d.hint(format!("a similar name exists: `{similar}`")),
            None => d,
        }
    }

    /// The names of the variables in scope.
    pub(crate) fn local_names(&self) -> Vec<&str> {
        let syms = self.scopes.iter().flat_map(|s| s.keys());
        syms.map(|&s| self.name(s)).collect()
    }

    /// The names of the functions a call can name.
    pub(crate) fn fn_names(&self) -> Vec<&str> {
        let user = self.fn_by_name.keys().map(|&s| self.name(s));
        user.chain(BUILTIN_FNS).collect()
    }

    /// The names of the types a program can write.
    pub(crate) fn type_names(&self) -> Vec<&str> {
        let user = self.type_by_name.keys().map(|&s| self.name(s));
        user.chain(BUILTIN_TYPES).collect()
    }

    /// The fields of the struct type `ty`.
    pub(crate) fn field_names(&self, ty: Ty) -> Vec<&str> {
        match self.t.tcx.adt_of(ty) {
            Some((_, def)) if !def.is_enum() => {
                def.fields().iter().map(|f| f.name.as_str()).collect()
            }
            _ => vec![],
        }
    }

    /// The variants of the enum type `ty`.
    pub(crate) fn variant_names(&self, ty: Ty) -> Vec<&str> {
        match self.t.tcx.adt_of(ty) {
            Some((_, def)) => def.variants().iter().map(|v| v.name.as_str()).collect(),
            None => vec![],
        }
    }

    /// The methods (with a `self` receiver) of the user type `ty`, or its
    /// associated functions (without one).
    pub(crate) fn user_method_names(&self, ty: Ty, with_receiver: bool) -> Vec<&str> {
        let fns = self.methods.iter().filter(|((owner, _), _)| *owner == ty);
        fns.filter(|(_, id)| self.t.fn_info(**id).receiver.is_some() == with_receiver)
            .map(|((_, sym), _)| self.name(*sym))
            .chain(with_receiver.then_some("clone"))
            .collect()
    }

    /// The number of arguments of the method `sym` of `ty` (after
    /// auto-deref), if `ty` has such a method: for the hint on `v.len`
    /// written without parentheses.
    fn method_arity(&mut self, ty: Ty, sym: Symbol) -> Option<usize> {
        let name = self.name(sym).to_string();
        let name = name.as_str();
        let conversion = name
            .strip_prefix("as_")
            .and_then(crate::check::primitive_type)
            .is_some_and(|target| self.can_convert(ty, target));
        if name == "clone" || conversion {
            return Some(0);
        }
        if ty == Ty::STRING {
            let m = StringMethod::named(name)?;
            return Some(self.string_sig(m).0.len());
        }
        if self.t.tcx.vec_elem(ty).is_some() {
            let m = VecMethod::named(name)?;
            return Some(self.vec_sig(m, ty).0.len());
        }
        if let Some(which) = self.t.tcx.builtin_enum_of(ty) {
            let methods: &[&str] = match which {
                BuiltinEnum::Option => &["is_some", "is_none", "unwrap"],
                BuiltinEnum::Result => &["is_ok", "is_err", "unwrap", "ok", "err"],
            };
            return match name {
                "unwrap_or" => Some(1),
                _ if methods.contains(&name) => Some(0),
                _ => None,
            };
        }
        let id = *self.methods.get(&(ty, sym))?;
        let info = self.t.fn_info(id);
        info.receiver?;
        Some(info.sig.params.len() - 1)
    }

    /// The hint for `base.name`, which names no field of `ty`: call the
    /// method of that name, or use a similar field.
    pub(crate) fn unknown_field_hint(
        &mut self,
        d: Diagnostic,
        base: ExprId,
        ty: Ty,
        name: Symbol,
    ) -> Diagnostic {
        let method = self.name(name).to_string();
        if let Some(arity) = self.method_arity(ty, name) {
            let args = if arity == 0 { "" } else { ".." };
            let call = match self.expr_text(base) {
                Some(base) => format!("{base}.{method}({args})"),
                None => format!("{method}({args})"),
            };
            return d.hint(format!("`{method}` is a method; call it: `{call}`"));
        }
        self.similar_name_hint(d, name, self.field_names(ty))
    }

    /// `e` as written, if it is a place (`x`, `p.name`, `v[i]`); other
    /// expressions can't be shown in a hint.
    pub(crate) fn expr_text(&self, e: ExprId) -> Option<String> {
        match self.m.expr(e).kind {
            ExprKind::Name(_)
            | ExprKind::Field(..)
            | ExprKind::TupleField(..)
            | ExprKind::Index(..)
            | ExprKind::Deref(_) => Some(self.place_text(e)),
            _ => None,
        }
    }

    /// A mechanical fix for using `e`, of type `found`, where `expected`
    /// is required.
    pub(crate) fn mismatch_hint(&self, e: ExprId, found: Ty, expected: Ty) -> Option<String> {
        let tcx = &self.t.tcx;
        // `f(x)` where `f` takes `&T`: borrow `x`.
        if let TyKind::Ref(mutable, inner) = *tcx.kind(expected)
            && inner == found
        {
            let amp = if mutable { "&mut " } else { "&" };
            return Some(match self.expr_text(e) {
                Some(text) => format!("borrow it: `{amp}{text}`"),
                None => format!("borrow it with `{}`", amp.trim_end()),
            });
        }
        let numeric = |t: Ty| tcx.is_int(t) || tcx.is_float(t);
        if !numeric(found) || !numeric(expected) {
            return None;
        }
        // `let y: f64 = 1`: an integer literal doesn't become a float.
        if tcx.is_float(expected) {
            let literal = match self.m.expr(e).kind {
                ExprKind::Int(v) => Some(v.to_string()),
                ExprKind::Unary(UnOp::Neg, a) => match self.m.expr(a).kind {
                    ExprKind::Int(v) => Some(format!("-{v}")),
                    _ => None,
                },
                _ => None,
            };
            if let Some(literal) = literal {
                return Some(format!("write it as a float literal: `{literal}.0`"));
            }
        }
        if self.is_number_literal(e) {
            return None;
        }
        let method = format!("as_{}", self.ty_name(expected));
        Some(match self.expr_text(e) {
            Some(text) => format!("convert it: `{text}.{method}()`"),
            None => format!("convert it with `.{method}()`"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("length", "length"), 0);
        assert_eq!(edit_distance("lenght", "length"), 2);
        assert_eq!(edit_distance("alpah", "alpha"), 2);
        assert_eq!(edit_distance("cont", "count"), 1);
        assert_eq!(edit_distance("counts", "count"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("héllo", "hello"), 1);
    }

    #[test]
    fn similar_names() {
        let names = ["length", "width", "len"];
        assert_eq!(similar_name("lenght", names), Some("length"));
        assert_eq!(similar_name("widht", names), Some("width"));
        assert_eq!(similar_name("height", names), None);
        // Short names match too much to be useful.
        assert_eq!(similar_name("ln", names), None);
        assert_eq!(similar_name("std", ["s", "st"]), Some("st"));
        assert_eq!(similar_name("std", ["s", "x"]), None);
        // The closest wins, then the first in order.
        assert_eq!(similar_name("lenn", names), Some("len"));
        assert_eq!(similar_name("abc", ["abd", "abe"]), Some("abd"));
        assert_eq!(similar_name("abc", ["abe", "abd"]), Some("abd"));
    }
}
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 607192c..01f36fd 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -6,6 +6,7 @@ mod exhaust;
 mod expr;
 mod for_loop;
 pub mod format;
+mod hints;
 mod option;
 mod own;
 mod pat;
```

Modify `crates/ferro_sema/src/option.rs`:

```diff
diff --git a/crates/ferro_sema/src/option.rs b/crates/ferro_sema/src/option.rs
index 1bb6ef9..4bf267c 100644
--- a/crates/ferro_sema/src/option.rs
+++ b/crates/ferro_sema/src/option.rs
@@ -232,19 +232,24 @@ impl Checker<'_> {
                     "no method named `{method}` found for type `{}`",
                     self.ty_name(ty)
                 );
-                let methods = match which {
-                    BuiltinEnum::Option => {
-                        "`is_some`, `is_none`, `unwrap`, `unwrap_or` and `clone`"
-                    }
-                    BuiltinEnum::Result => {
-                        "`is_ok`, `is_err`, `unwrap`, `unwrap_or`, `ok`, `err` and `clone`"
-                    }
+                let names: &[&str] = match which {
+                    BuiltinEnum::Option => &["is_some", "is_none", "unwrap", "unwrap_or", "clone"],
+                    BuiltinEnum::Result => &[
+                        "is_ok",
+                        "is_err",
+                        "unwrap",
+                        "unwrap_or",
+                        "ok",
+                        "err",
+                        "clone",
+                    ],
                 };
-                self.err(
-                    Diagnostic::error("E0225", msg)
-                        .primary(name.span, "method not found")
-                        .hint(format!("{} has {methods}", Generic::of(which).a_value())),
-                );
+                let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
+                let (last, rest) = quoted.split_last().unwrap();
+                let methods = format!("{} and {last}", rest.join(", "));
+                let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
+                let d = self.similar_name_hint(d, name.sym, names.iter().copied());
+                self.err(d.hint(format!("{} has {methods}", Generic::of(which).a_value())));
                 return Ty::ERROR;
             }
         };
```

Modify `crates/ferro_sema/src/pat.rs`:

```diff
diff --git a/crates/ferro_sema/src/pat.rs b/crates/ferro_sema/src/pat.rs
index 4d3ed0e..40de818 100644
--- a/crates/ferro_sema/src/pat.rs
+++ b/crates/ferro_sema/src/pat.rs
@@ -178,9 +178,9 @@ impl Checker<'_> {
                             self.name(name.sym),
                             self.ty_name(ty)
                         );
-                        self.err(
-                            Diagnostic::error("E0234", msg).primary(name.span, "unknown variant"),
-                        );
+                        let d =
+                            Diagnostic::error("E0234", msg).primary(name.span, "unknown variant");
+                        self.err(self.similar_name_hint(d, name.sym, self.variant_names(ty)));
                     } else {
                         self.pat_mismatch(span, ty, "a variant pattern");
                     }
@@ -224,7 +224,8 @@ impl Checker<'_> {
         };
         if ty.is_none() {
             let msg = format!("cannot find type `{}` in this scope", self.name(name.sym));
-            self.err(Diagnostic::error("E0204", msg).primary(name.span, "not found"));
+            let d = Diagnostic::error("E0204", msg).primary(name.span, "not found");
+            self.err(self.similar_name_hint(d, name.sym, self.type_names()));
         }
         ty.filter(|t| *t != Ty::ERROR)
     }
@@ -431,7 +432,8 @@ impl Checker<'_> {
                     def.name,
                     self.name(f.name.sym)
                 );
-                self.err(Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field"));
+                let d = Diagnostic::error("E0224", msg).primary(f.name.span, "unknown field");
+                self.err(self.similar_name_hint(d, f.name.sym, self.field_names(ty)));
                 self.bind_names_as_error(f.pat, mutable, b);
                 continue;
             };
```

Modify `crates/ferro_sema/src/string.rs`:

```diff
diff --git a/crates/ferro_sema/src/string.rs b/crates/ferro_sema/src/string.rs
index 506871c..1a1e0c3 100644
--- a/crates/ferro_sema/src/string.rs
+++ b/crates/ferro_sema/src/string.rs
@@ -47,11 +47,10 @@ impl Checker<'_> {
         let Some(m) = StringMethod::named(&method) else {
             self.check_args_only(args);
             let msg = format!("no method named `{method}` found for type `String`");
-            self.err(
-                Diagnostic::error("E0225", msg)
-                    .primary(name.span, "method not found")
-                    .hint(format!("a `String` has {STRING_METHODS}")),
-            );
+            let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
+            let names = StringMethod::ALL.map(|m| m.name());
+            let d = self.similar_name_hint(d, name.sym, names.into_iter().chain(["clone"]));
+            self.err(d.hint(format!("a `String` has {STRING_METHODS}")));
             return Ty::ERROR;
         };
         if m.receiver() == ReceiverKind::RefMut {
```

Modify `crates/ferro_sema/src/vec.rs`:

```diff
diff --git a/crates/ferro_sema/src/vec.rs b/crates/ferro_sema/src/vec.rs
index 0bb6414..8fe3d7f 100644
--- a/crates/ferro_sema/src/vec.rs
+++ b/crates/ferro_sema/src/vec.rs
@@ -153,11 +153,10 @@ impl Checker<'_> {
                 "no method named `{method}` found for type `{}`",
                 self.ty_name(vec_ty)
             );
-            self.err(
-                Diagnostic::error("E0225", msg)
-                    .primary(name.span, "method not found")
-                    .hint(format!("a `Vec` has {VEC_METHODS}")),
-            );
+            let d = Diagnostic::error("E0225", msg).primary(name.span, "method not found");
+            let names = VecMethod::ALL.map(|m| m.name());
+            let d = self.similar_name_hint(d, name.sym, names.into_iter().chain(["clone"]));
+            self.err(d.hint(format!("a `Vec` has {VEC_METHODS}")));
             return Ty::ERROR;
         };
         let elem = self.t.tcx.vec_elem(vec_ty).expect("a vector type");
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `move_locations.fe`, `hint_mismatches.fe`, `hint_similar_names.fe` and `hint_method_as_field.fe`; `deep_expressions.fe` under cc, tcc and the sanitizers; the six `driver_errors` tests; the sema tests `mismatch_hints`, `similar_name_hints` and `method_named_as_a_field_hints`; `edit_distances` and `similar_names`; the borrowck test `labels_point_at_the_operands`; and the updated FIR pretty and drop-elaboration tests.

- [ ] **Step 5: Update the language documentation**

Update the docs:
- **Chapter 16:** the `.fe` requirement; `build` refusing to overwrite the source; the `-o` row; C-compiler failure versus ICE; the large compiler stack; the exit-status rows for 1 and 2.
- **Chapter 17:** a paragraph on where `^^^` points, and the hint table.
- **Chapter 12:** the `unwrap_or` wording.
- **README:** a status row, "Diagnostics that point at the problem, hints for mechanical fixes | Implemented".

Modify `docs/language/12-option-and-result.md`:

```diff
diff --git a/docs/language/12-option-and-result.md b/docs/language/12-option-and-result.md
index 00bbaa4..fe1a187 100644
--- a/docs/language/12-option-and-result.md
+++ b/docs/language/12-option-and-result.md
@@ -108,7 +108,7 @@ println("{:?}", check(500).err())  // Some(TooBig(500))
 
 - **Borrowing methods.** `is_some`, `is_none`, `is_ok` and `is_err` only look at the value, so they work through references and boxes and leave the value usable.
 - **Moving methods.** `unwrap`, `unwrap_or`, `ok` and `err` take the value apart, so they move it. Using it afterwards is E0301. Calling them through a reference is E0305, and on a field or a box it is E0306, as for any method that takes `self` by value. Call `.clone()` first if you need to keep the original.
-- **`unwrap_or` always evaluates its argument (eagerly).** The receiver is taken first, then the default is always computed, even when it isn't needed, so `o.unwrap_or({ o = Some(z); d })` returns the old value of `o`. Then whichever value isn't returned is dropped: the default when the value is `Some` or `Ok`, the `Err` value otherwise.
+- **`unwrap_or` always evaluates its argument eagerly.** The receiver is read before the argument, then the default is computed, even when it isn't needed, so `o.unwrap_or({ o = Some(z); d })` returns the old value of `o`. Then whichever value isn't returned is dropped: the default when the value is `Some` or `Ok`, the `Err` value otherwise.
 - **Other methods.** Any other method name is E0225. `map`, `and_then` and the others need closures, and are *planned*, as is `expect`.
 
 ### `unwrap` panics
```

Modify `docs/language/16-the-ferro-tool.md`:

```diff
diff --git a/docs/language/16-the-ferro-tool.md b/docs/language/16-the-ferro-tool.md
index 1ea21f6..ca91395 100644
--- a/docs/language/16-the-ferro-tool.md
+++ b/docs/language/16-the-ferro-tool.md
@@ -10,6 +10,8 @@ ferro <command> <file.fe> [options]
 | `ferro build main.fe` | Compiles to an executable named after the file (`./main`). |
 | `ferro check main.fe` | Reports errors and warnings without generating code. This is the fastest way to check a program. |
 
+The source file's name must end in `.fe`; anything else is a usage error (exit status 2), so a mistyped `ferro build main` can't write the executable over your source. For the same reason, `build` refuses an `-o` path that is the source file itself.
+
 All three commands print warnings to stderr. Warnings don't change the exit status.
 
 `ferro run` runs the program in the current directory, with the same standard input, output and error, so `printf '1\n2\n' | ferro run sum.fe` feeds it two lines for [`read_line`](15-input-and-files.md#read_line), and [`read_file`](15-input-and-files.md#read_file) finds relative paths from where you ran `ferro`.
@@ -17,7 +19,7 @@ All three commands print warnings to stderr. Warnings don't change the exit stat
 | Option | Meaning |
 |---|---|
 | `--release` | Optimize (`-O2`) and let integer overflow wrap ([chapter 5](05-printing-panics-and-overflow.md#runtime-checks)). |
-| `-o <path>` | Output path for `build`. |
+| `-o <path>` | Output path for `build`. Its directory must exist, and it can't be a directory or the source file. |
 | `--emit=c` | Also write the generated C to `<name>.c` in the current directory, for curiosity or debugging. |
 | `--timings` | Print the time spent in each compiler stage to stderr. |
 | `--cc=<path>` | The C compiler to use. The default is `$CC`, then `tcc` (debug builds only, when installed), then `cc`. |
@@ -33,12 +35,16 @@ main.fe → lex → parse → type check → FIR (control-flow graph) → C →
 
 Ferro currently generates C and hands it to a C compiler, so you need `cc` (gcc or clang) installed. Installing `tcc` makes debug builds much faster. A native backend that skips C for debug builds is *planned* for v0.5.
 
+The generated C always compiles, so if the C compiler rejects it, `ferro` reports an internal compiler error that names the compiler (exit status 101). If `--cc` or `$CC` points at something unusual, that may be the cause. A C compiler that can't be started at all is an ordinary error (exit status 1).
+
+The compiler runs on a thread with a large stack, so very deeply nested code, such as a generated sum of thousands of terms, compiles.
+
 ## Exit status
 
 | Status | Meaning |
 |---|---|
 | 0 | Success |
-| 1 | The program has compile errors, or a file could not be read |
-| 2 | Bad command-line usage |
+| 1 | The program has compile errors, a file could not be read or written, or the C compiler could not be started |
+| 2 | Bad command-line usage, including a source file whose name doesn't end in `.fe` |
 | 101 | An internal compiler error (a bug in ferro; please report it), or `ferro run` of a program that panicked |
 | 128 + n | `ferro run` only: the program was killed by signal number `n` (for example 143 for SIGTERM) |
```

Modify `docs/language/17-errors.md`:

````diff
diff --git a/docs/language/17-errors.md b/docs/language/17-errors.md
index b9ec152..40e497f 100644
--- a/docs/language/17-errors.md
+++ b/docs/language/17-errors.md
@@ -10,6 +10,18 @@ error[E0201]: cannot find value `x` in this scope
   |     ^ not found in this scope
 ```
 
+The `^^^` label points at the problem itself: for a value used after a move, the variable or field where it is used (`c.name` inside `println("{}", c.name)`), not the whole call. Other labels, marked `---`, give context, such as where the value moved.
+
+When there is a mechanical fix, a `hint` line says what to write:
+
+| Problem | Hint |
+|---|---|
+| An unknown variable, function, type, field, method or variant with a similar name in scope (at most two letters added, removed or changed, for names longer than two letters) | ``a similar name exists: `length` `` |
+| A value passed where a reference is expected (E0202) | ``borrow it: `&x` ``, or `` `&mut x` `` |
+| One numeric type where another is expected (E0202) | ``convert it: `a.as_i64()` `` |
+| An integer literal where a float is expected (E0202) | ``write it as a float literal: `1.0` `` |
+| A method named like a field, without parentheses (E0224) | `` `len` is a method; call it: `v.len()` `` |
+
 On a terminal, the output is coloured the way rustc colours it: errors are red and warnings yellow, the `^^^` under the problem takes the same colour, and the line numbers and the `---` under related places are blue. Output piped to a file or another program is plain text; [`--color`](16-the-ferro-tool.md) changes this.
 
 The compiler reports as many independent errors as it can in one run.
````

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index c950264..46f8642 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -60,6 +60,7 @@ $ ferro run fib.fe
 | Enums with data | Implemented |
 | `match`, `if let`, `while let`, all pattern forms | Implemented |
 | Exhaustiveness and unreachable-arm checking | Implemented |
+| Diagnostics that point at the problem, hints for mechanical fixes ([chapter 17](17-errors.md)) | Implemented |
 | Ownership: moves, use-after-move checks, `.clone()` | Implemented |
 | References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references, conversions at calls | Implemented |
 | Aliasing checks | Implemented |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "fix: precise diagnostic locations, hints for mechanical fixes, and safe driver errors"
```

---

### Task 3: `#line` directives that point back to `.fe` source

Spec §3 says the generated C "includes `#line` directives so C-level debugging points back to `.fe` lines". This task adds them.

- **The path.**
  - `SourceFile` gains `pub path: Option<String>`. `SourceFile::new` sets it to `None`.
  - `main.rs` sets it from `std::fs::canonicalize(&args.file)`, so `build`, `run` and `--emit=c` all name the absolute path.
  - The harness and unit tests leave it unset, and the `SourceFile` name is used instead.
  - It is written with the existing `c_string`, which escapes `"`, `\`, `?`, control bytes and non-ASCII as octal. gcc, clang and tcc all decode these in `#line`.
- **Function bodies.**
  - `FnGen::mark_line(span)` records `(offset in out, .fe line)` before every FIR statement and call terminator with a non-default span.
  - After the body, `pin_lines(start)` walks the body's C lines. It inserts `#line L "PATH"` wherever the line number the C compiler would assign differs from the wanted `.fe` line. A `.fe` statement that spans several C lines therefore keeps its line.
  - The closing `}` is pinned too. Lines before the first mark (local declarations, `bb0:;`) keep their C numbers.
- **Generated-only code.**
  - `LineMap` counts the output's lines incrementally.
  - `reset` writes `#line N "<stem>.c"`, where `N` is the real next line. It is called once after the `#include` (before the types and glue) and after every function body, which also covers the next signature and the C `main`.
  - So with `--emit=c`, an error in glue names a true line of `<stem>.c`.
- **tcc.** tcc 0.9.27 prefixes every `#line` file name with the directory of the file it compiles, even an absolute one. So `build_executable` now runs the C compiler with `current_dir` set to the build directory, passes `main.c` and `ferro_rt.c` by name, and makes `-o` absolute with `std::path::absolute`.
- **Debug info.** Debug builds already pass `-g`, so DWARF (gcc, clang) and stabs (tcc) carry `.fe` lines, and `gdb ./prog` shows Ferro source.

**Files:**
- Modify: `Cargo.lock`
- Modify: `crates/ferro_codegen_c/Cargo.toml`
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_diag/src/source.rs`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_driver/src/main.rs`
- Test: `crates/ferro_driver/tests/emit_c.rs`
- Modify: `docs/language/16-the-ferro-tool.md`
- Modify: `docs/language/README.md`

**Interfaces:**
- Consumes: Task 2's `build_executable` (with `check_output_path`) and `main.rs`; Plan 1's `ferro_codegen_c::c_string` and `SourceFile::line_col`.
- Produces:
  - **`ferro_diag`:** `SourceFile.path: Option<String>` (`pub`). `SourceFile::new` sets `None`. Later tasks and tests set it with `file.path = Some(..)`.
  - **`ferro_codegen_c`:**
    - the private `struct LineMap { source, c_file, lines, scanned }` with `new(&SourceFile)` and `reset(&mut self, out: &mut String)`;
    - the `FnGen` fields `source: &str` and `marks: Vec<(usize, usize)>`;
    - `FnGen::{mark_line(Span), pin_lines(start: usize)}`.

    `generate`'s signature is unchanged. `ferro_syntax` becomes a dev-dependency for the codegen unit tests, with their helpers `generate_c` and `presumed_lines`.
  - **Driver:** `build_executable` runs cc in its build directory, on `main.c` and `ferro_rt.c`, with an absolute `-o`. `main.rs` sets `file.path`.
  - The test file `crates/ferro_driver/tests/emit_c.rs`.

- [ ] **Step 1: Write the failing tests**

Add `crates/ferro_driver/tests/emit_c.rs`. Its program recurses until the stack runs out, from line 2.

- **`emit_c_points_at_the_absolute_fe_path`** runs `ferro build prog.fe --emit=c` with a relative path in a temporary directory. It then checks two things:
  - `#line 2` and `#line 3` name the `c_string` of the canonical absolute path;
  - the line before `int main(void) {` is `#line M "prog.c"`, where `M` is that line's true number.
- **`sanitizer_reports_name_fe_lines`** builds the program with sanitizers through `build_executable`, with `file.path` set, and expects `stack-overflow`. When the report is symbolized, it also expects `<path>:2`. It skips when `$CC` is tcc, or when the report isn't symbolized.

The codegen unit tests `line_directives_point_at_fe_lines` and `line_directives_name_the_escaped_path` live in `ferro_codegen_c/src/lib.rs`, so they come with the implementation in Step 3.

Create `crates/ferro_driver/tests/emit_c.rs`:

```rust
//! The generated C's `#line` directives, through the `ferro` binary and the
//! sanitizer build.

use std::process::Command;

use ferro_diag::SourceFile;
use ferro_driver::{BuildOptions, Timings};

/// Recurses until the stack runs out: a sanitizer report from line 2.
const DEEP: &str = "\
fn depth(n: int) -> int {
    let d = depth(n + 1)
    d + 1
}

fn main() {
    println(\"{}\", depth(0))
}
";

#[test]
fn emit_c_points_at_the_absolute_fe_path() {
    let dir = ferro_driver::temp_dir("ferro-emit-c").unwrap();
    std::fs::write(dir.join("prog.fe"), DEEP).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ferro"))
        .args(["build", "prog.fe", "--emit=c"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(dir.join("prog.c")).unwrap();
    let path = dir.join("prog.fe").canonicalize().unwrap();
    let path = ferro_codegen_c::c_string(&path.to_string_lossy());
    assert!(c.contains(&format!("#line 2 {path}\n")), "{c}");
    assert!(c.contains(&format!("#line 3 {path}\n")), "{c}");
    // Code with no `.fe` source names the lines of `prog.c` itself.
    let main = c.lines().position(|l| l == "int main(void) {").unwrap();
    assert_eq!(
        c.lines().nth(main - 1),
        Some(format!("#line {} \"prog.c\"", main + 1).as_str())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sanitizer_reports_name_fe_lines() {
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    if cc.contains("tcc") {
        eprintln!("skipping sanitizer_reports_name_fe_lines: `{cc}` has no sanitizers");
        return;
    }
    let dir = ferro_driver::temp_dir("ferro-deep").unwrap();
    let path = dir.join("deep.fe").to_string_lossy().into_owned();
    let mut file = SourceFile::new("deep.fe", DEEP);
    file.path = Some(path.clone());
    let exe = dir.join("deep");
    let opts = BuildOptions {
        sanitize: true,
        ..BuildOptions::default()
    };
    ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()).unwrap();
    let output = Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("stack-overflow"), "{stderr}");
    // Frames carry file names only when a symbolizer is installed.
    if !stderr.contains(" in f_depth ") {
        eprintln!("skipping sanitizer_reports_name_fe_lines: the report is not symbolized");
        return;
    }
    assert!(stderr.contains(&format!("{path}:2")), "{stderr}");
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_driver --test emit_c`

Expected: `emit_c.rs` fails to compile with E0609, ``no field `path` on type `SourceFile` ``, at `file.path = Some(path.clone())`. The `cli` and `driver_errors` tests and the rest of the workspace still pass.

- [ ] **Step 3: Implement**

Apply the changes below, including the `[dev-dependencies]` entry in `crates/ferro_codegen_c/Cargo.toml` and the matching `Cargo.lock` line.

Modify `Cargo.lock`:

```diff
diff --git a/Cargo.lock b/Cargo.lock
index 5a48eb0..654f18c 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -19,6 +19,7 @@ dependencies = [
  "ferro_diag",
  "ferro_fir",
  "ferro_sema",
+ "ferro_syntax",
 ]
 
 [[package]]
```

Modify `crates/ferro_codegen_c/Cargo.toml`:

```diff
diff --git a/crates/ferro_codegen_c/Cargo.toml b/crates/ferro_codegen_c/Cargo.toml
index b2814c7..5b0ba5c 100644
--- a/crates/ferro_codegen_c/Cargo.toml
+++ b/crates/ferro_codegen_c/Cargo.toml
@@ -8,3 +8,6 @@ license.workspace = true
 ferro_diag.workspace = true
 ferro_sema.workspace = true
 ferro_fir.workspace = true
+
+[dev-dependencies]
+ferro_syntax.workspace = true
```

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 739e743..891e5a2 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -1,6 +1,7 @@
 //! FIR -> C11. The output `#include`s `ferro_rt.h` from `ferro_runtime`.
 
 use std::fmt::Write;
+use std::path::Path;
 
 use ferro_diag::{SourceFile, Span};
 use ferro_fir::*;
@@ -20,9 +21,11 @@ pub struct CodegenOptions {
 
 pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> String {
     let mut out = String::new();
+    let mut lines = LineMap::new(file);
     out.push_str("/* Generated by ferro. Do not edit. */\n");
     let _ = writeln!(out, "#define FERRO_CHECKED {}", opts.checked as u8);
     out.push_str("#include \"ferro_rt.h\"\n\n");
+    lines.reset(&mut out);
     types::emit_types(m, &mut out);
     for f in &m.fns {
         let _ = writeln!(out, "{};", signature(m, f));
@@ -35,8 +38,11 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
             file,
             out: &mut out,
             span: Span::default(),
+            source: &lines.source,
+            marks: Vec::new(),
         }
         .emit();
+        lines.reset(&mut out);
     }
     let _ = writeln!(
         out,
@@ -46,6 +52,46 @@ pub fn generate(m: &FirModule, file: &SourceFile, opts: &CodegenOptions) -> Stri
     out
 }
 
+/// Writes the `#line` directives that leave function bodies. Code with no
+/// `.fe` source (types, glue, declarations, the C `main`) is mapped to
+/// the generated file itself, `<stem>.c`, so an error in it names a real
+/// line of the file `--emit=c` writes.
+struct LineMap {
+    /// The `.fe` path, as a C string literal.
+    source: String,
+    /// The generated file's name, as a C string literal.
+    c_file: String,
+    /// The number of lines in `out[..scanned]`.
+    lines: usize,
+    scanned: usize,
+}
+
+impl LineMap {
+    fn new(file: &SourceFile) -> LineMap {
+        let stem = Path::new(&file.name)
+            .file_stem()
+            .map(|s| s.to_string_lossy().into_owned())
+            .unwrap_or_else(|| "out".to_string());
+        LineMap {
+            source: c_string(file.path.as_deref().unwrap_or(&file.name)),
+            c_file: c_string(&format!("{stem}.c")),
+            lines: 0,
+            scanned: 0,
+        }
+    }
+
+    /// Maps the lines after the end of `out` back to the generated C.
+    fn reset(&mut self, out: &mut String) {
+        debug_assert!(out.ends_with('\n'));
+        self.lines += out[self.scanned..].bytes().filter(|&b| b == b'\n').count();
+        // `#line N` numbers the line after the directive, which is the
+        // second line from here.
+        let _ = writeln!(out, "#line {} {}", self.lines + 2, self.c_file);
+        self.lines += 1;
+        self.scanned = out.len();
+    }
+}
+
 /// A C expression for an integer constant of type `it`.
 fn int_const(it: IntTy, v: i128) -> String {
     match it {
@@ -111,6 +157,11 @@ struct FnGen<'a> {
     /// The span of the statement or call being emitted: where a bad index
     /// in one of its places panics.
     span: Span,
+    /// The `.fe` path for `#line`, as a C string literal.
+    source: &'a str,
+    /// `(offset in out, .fe line)`: the C from each offset on was
+    /// generated for that line.
+    marks: Vec<(usize, usize)>,
 }
 
 impl FnGen<'_> {
@@ -122,6 +173,7 @@ impl FnGen<'_> {
             }
             let _ = writeln!(self.out, "    {} _{i};", c_type(self.m, l.ty));
         }
+        let body = self.out.len();
         // Code after a `!` value, as in `g(1, return n)`, is unreachable
         // and may use the never-made value; it isn't emitted.
         let reachable = self.reachable();
@@ -135,7 +187,34 @@ impl FnGen<'_> {
             }
             self.terminator(&bb.term);
         }
-        self.out.push_str("}\n\n");
+        self.out.push_str("}\n");
+        self.pin_lines(body);
+        self.out.push('\n');
+    }
+
+    /// Adds `#line` directives to the body written from `start` on, so
+    /// that each C line names the `.fe` line it was generated for. A
+    /// directive numbers the C line after it, and the lines after that
+    /// count up from there, so one is needed wherever the count would
+    /// name the wrong line: before almost every line.
+    fn pin_lines(&mut self, start: usize) {
+        let body = self.out.split_off(start);
+        let mut marks = self.marks.iter().peekable();
+        let (mut pos, mut line, mut next) = (start, 0, 0);
+        for text in body.split_inclusive('\n') {
+            while let Some(&(_, l)) = marks.next_if(|&&(at, _)| at <= pos) {
+                line = l;
+            }
+            // Until the first mark, the lines keep their C numbers.
+            if line != 0 {
+                if line != next {
+                    let _ = writeln!(self.out, "#line {line} {}", self.source);
+                }
+                next = line + 1;
+            }
+            self.out.push_str(text);
+            pos += text.len();
+        }
     }
 
     /// Which blocks can be reached from the entry block.
@@ -151,6 +230,15 @@ impl FnGen<'_> {
         seen
     }
 
+    /// Records that the C written next is for the `.fe` line of `span`,
+    /// if it has one. `pin_lines` turns the marks into `#line`s.
+    fn mark_line(&mut self, span: Span) {
+        if span != Span::default() {
+            let (line, _) = self.file.line_col(span.lo);
+            self.marks.push((self.out.len(), line));
+        }
+    }
+
     fn loc(&self, span: Span) -> String {
         c_string(&self.file.location(span.lo))
     }
@@ -339,6 +427,7 @@ impl FnGen<'_> {
 
     fn statement(&mut self, s: &Statement) {
         self.span = s.span;
+        self.mark_line(s.span);
         match &s.kind {
             StatementKind::Assign(place, rv) => {
                 let rhs = self.rvalue(rv, s.span);
@@ -510,6 +599,7 @@ impl FnGen<'_> {
                 span,
             } => {
                 self.span = *span;
+                self.mark_line(*span);
                 match callee {
                     Callee::Fn(i) => {
                         let args: Vec<String> = args.iter().map(|a| self.operand(a)).collect();
@@ -602,8 +692,94 @@ impl FnGen<'_> {
 
 #[cfg(test)]
 mod tests {
+    use ferro_diag::Diagnostics;
+    use ferro_syntax::{Interner, parse};
+
     use super::*;
 
+    /// The C for `file`, a program with no errors.
+    fn generate_c(file: &SourceFile) -> String {
+        let mut interner = Interner::new();
+        let mut diags = Diagnostics::new();
+        let m = parse(file, &mut interner, &mut diags);
+        let t = ferro_sema::check(&m, &interner, &mut diags);
+        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
+        let fir = ferro_fir::lower_module(&m, &t, &interner);
+        generate(&fir, file, &CodegenOptions { checked: true })
+    }
+
+    /// The file and line a C compiler gives each line of `c`, following
+    /// its `#line` directives (`None` for the directives themselves).
+    fn presumed_lines(c: &str) -> Vec<Option<(String, usize)>> {
+        let (mut file, mut next) = ("t.c".to_string(), 1);
+        c.lines()
+            .map(|text| {
+                if let Some(rest) = text.strip_prefix("#line ") {
+                    let (n, name) = rest.split_once(' ').unwrap();
+                    (file, next) = (name.trim_matches('"').to_string(), n.parse().unwrap());
+                    return None;
+                }
+                next += 1;
+                Some((file.clone(), next - 1))
+            })
+            .collect()
+    }
+
+    #[test]
+    fn line_directives_point_at_fe_lines() {
+        let src = "fn main() {\n    let v = vec[1, 2]\n    println(\"{} {}\", v.len(), 3)\n}\n";
+        let c = generate_c(&SourceFile::new("t.fe", src));
+        let lines: Vec<&str> = c.lines().collect();
+        let presumed = presumed_lines(&c);
+        let at = |needle: &str| {
+            let i = lines.iter().position(|l| l.contains(needle)).unwrap();
+            presumed[i].clone().unwrap()
+        };
+        assert_eq!(at("_from((int64_t"), ("t.fe".to_string(), 2));
+        // The call and every line of the multi-line print are on line 3.
+        assert_eq!(at(" = (int64_t)_3->len"), ("t.fe".to_string(), 3));
+        let body = lines
+            .iter()
+            .position(|l| l.contains(" f_main(void) {"))
+            .unwrap();
+        for (i, l) in lines.iter().enumerate().skip(body) {
+            if l.contains("ferro_write_") {
+                assert_eq!(presumed[i], Some(("t.fe".to_string(), 3)), "{l}");
+            }
+        }
+        // Everything outside function bodies, glue included, names its
+        // real line of the C file.
+        assert!(c.contains("#line 2 \"t.fe\""));
+        assert!(c.contains("#line 3 \"t.fe\""));
+        let first_glue = lines.iter().position(|l| l.starts_with("static ")).unwrap();
+        let first_reset = lines.iter().position(|l| l.starts_with("#line ")).unwrap();
+        assert!(first_reset < first_glue);
+        assert_eq!(
+            lines[first_reset],
+            format!("#line {} \"t.c\"", first_reset + 2)
+        );
+        for (i, l) in lines.iter().enumerate() {
+            if l.starts_with(|c: char| c.is_ascii_alphabetic()) && !l.starts_with("bb") {
+                assert_eq!(presumed[i], Some(("t.c".to_string(), i + 1)), "{l}");
+            }
+        }
+    }
+
+    #[test]
+    fn line_directives_name_the_escaped_path() {
+        // A one-line function: its first `#line` is for line 1.
+        let mut file = SourceFile::new("t.fe", "fn main() { println(\"hi\") }\n");
+        file.path = Some("/a \"b\"\\t.fe".to_string());
+        let c = generate_c(&file);
+        let presumed = presumed_lines(&c);
+        let print = c
+            .lines()
+            .position(|l| l.contains("ferro_write_str(stdout"))
+            .unwrap();
+        let path = "/a \\042b\\042\\134t.fe".to_string();
+        assert_eq!(presumed[print], Some((path, 1)), "{c}");
+    }
+
     #[test]
     fn c_string_escapes() {
         assert_eq!(c_string("hi"), "\"hi\"");
```

Modify `crates/ferro_diag/src/source.rs`:

```diff
diff --git a/crates/ferro_diag/src/source.rs b/crates/ferro_diag/src/source.rs
index f418c89..02df18d 100644
--- a/crates/ferro_diag/src/source.rs
+++ b/crates/ferro_diag/src/source.rs
@@ -3,6 +3,10 @@
 pub struct SourceFile {
     pub name: String,
     pub text: String,
+    /// The absolute path of the file, when it was read from disk. The
+    /// generated C's `#line` directives name it, so debuggers and
+    /// sanitizers find the source; `name` is used when it is unset.
+    pub path: Option<String>,
     line_starts: Vec<u32>,
 }
 
@@ -18,6 +22,7 @@ impl SourceFile {
         SourceFile {
             name: name.into(),
             text,
+            path: None,
             line_starts,
         }
     }
```

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index 5e5f9cd..60b2098 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -273,8 +273,7 @@ pub fn build_executable(
     check_output_path(out)?;
     let io = |e: std::io::Error| BuildError::Io(e.to_string());
     let dir = temp_dir("ferro-build").map_err(io)?;
-    let c_path = dir.join("main.c");
-    std::fs::write(&c_path, c).map_err(io)?;
+    std::fs::write(dir.join("main.c"), c).map_err(io)?;
     std::fs::write(dir.join(ferro_runtime::HEADER_NAME), ferro_runtime::HEADER).map_err(io)?;
     std::fs::write(dir.join(ferro_runtime::SOURCE_NAME), ferro_runtime::SOURCE).map_err(io)?;
 
@@ -294,10 +293,14 @@ pub fn build_executable(
     } else {
         cmd.args(["-O0", "-g"]);
     }
-    cmd.arg("-o")
-        .arg(out)
-        .arg(&c_path)
-        .arg(dir.join(ferro_runtime::SOURCE_NAME))
+    // The C compiler runs in `dir` and is given the C files by name: tcc
+    // puts the directory of the file it compiles in front of every
+    // `#line` path, even an absolute one.
+    cmd.current_dir(&dir)
+        .arg("-o")
+        .arg(std::path::absolute(out).map_err(io)?)
+        .arg("main.c")
+        .arg(ferro_runtime::SOURCE_NAME)
         .arg("-lm");
     let result = stage("cc", timings, || cmd.output());
     let _ = std::fs::remove_dir_all(&dir);
```

Modify `crates/ferro_driver/src/main.rs`:

```diff
diff --git a/crates/ferro_driver/src/main.rs b/crates/ferro_driver/src/main.rs
index bd6f1c7..698002a 100644
--- a/crates/ferro_driver/src/main.rs
+++ b/crates/ferro_driver/src/main.rs
@@ -143,7 +143,12 @@ fn main() -> ExitCode {
         .file_name()
         .map(|n| n.to_string_lossy().into_owned())
         .unwrap_or_default();
-    let file = SourceFile::new(name, text);
+    let mut file = SourceFile::new(name, text);
+    // The generated C's `#line` directives name the absolute path, so a
+    // debugger finds the source from any directory.
+    file.path = std::fs::canonicalize(&args.file)
+        .ok()
+        .map(|p| p.to_string_lossy().into_owned());
     let stem = args
         .file
         .file_stem()
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including the codegen tests `line_directives_point_at_fe_lines` and `line_directives_name_the_escaped_path`, the `emit_c` tests `emit_c_points_at_the_absolute_fe_path` and `sanitizer_reports_name_fe_lines` (which may print a skip message when the sanitizer report isn't symbolized), and `generated_c_is_iso_c11`, since `#line` is ISO C. The run tests under tcc still pass, now built from inside the build directory.

- [ ] **Step 5: Update the language documentation**

Add a "Debugging" subsection to chapter 16's "How it compiles". It covers `-g` and `#line`, a `gdb` example, sanitizer stack traces, glue keeping `<name>.c` lines, and release builds having no debug info. Then add the README status row for debug builds that map back to `.fe` lines.

Modify `docs/language/16-the-ferro-tool.md`:

````diff
diff --git a/docs/language/16-the-ferro-tool.md b/docs/language/16-the-ferro-tool.md
index ca91395..2258444 100644
--- a/docs/language/16-the-ferro-tool.md
+++ b/docs/language/16-the-ferro-tool.md
@@ -39,6 +39,19 @@ The generated C always compiles, so if the C compiler rejects it, `ferro` report
 
 The compiler runs on a thread with a large stack, so very deeply nested code, such as a generated sum of thousands of terms, compiles.
 
+### Debugging
+
+Debug builds (the default) pass `-g` to the C compiler, and the generated C has `#line` directives that point each line of a function back at the `.fe` line it came from, by its absolute path. So a debugger shows your Ferro source, not the C:
+
+```
+$ ferro build main.fe
+$ gdb ./main
+(gdb) break main.fe:12
+(gdb) run
+```
+
+Breakpoints, stepping and backtraces use `.fe` lines. So do the stack traces in sanitizer reports. Code that has no `.fe` source, such as the generated helpers for vectors and drops, keeps the lines of the C file itself: with `--emit=c` they are real lines of `<name>.c`. Release builds have no debug information.
+
 ## Exit status
 
 | Status | Meaning |
````

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 46f8642..101b37f 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -71,6 +71,7 @@ $ ferro run fib.fe
 | `Vec[T]`, `vec[...]`, indexing with bounds checks, `String.chars`/`split_whitespace` | Implemented |
 | `for` loops over integer ranges, `&v` and `&mut v`; loop-variable borrows | Implemented |
 | `read_line`, `read_file` | Implemented |
+| Debug builds that `gdb` and sanitizers map back to `.fe` lines (`#line`) | Implemented |
 | The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc`, `--color` | Implemented |
 | Coloured diagnostics | Implemented |
 | Example programs in `examples/` | Planned (Plan 5) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat(codegen): #line directives that point back to .fe source"
```

---

### Task 4: `examples/` with fizzbuzz, bintree, json_tokenizer, wordfreq and shapes

Spec §6 names the example programs. This task moves them into `examples/`, where the harness runs them like any run test.

- **Moves.** `git mv tests/run/{bintree,json_tokenizer,wordfreq}.fe examples/`. Each gets a header for newcomers: what it does, which features it shows, and how to run it (`ferro run examples/x.fe`, from the repository root). Their `// expect:` blocks stay.
  - **`bintree.fe`:** the counter loop in `main` becomes `for i in 0..10`. The output is unchanged.
  - **`json_tokenizer.fe`:** the header is rewritten and two comments are added. The output is unchanged.
  - **`wordfreq.fe`:**
    - It reads one line of stdin as a path (trimmed). An empty or blank line means `examples/wordfreq.txt`.
    - It reads the file with `read_file`. On an error it runs `eprintln("error: {}", e)` and returns.
    - It splits the text with `split_whitespace`, and counts lines with a new `count_lines`.
    - The last expected line, `("THE", 5) 0`, and the two statements behind it are dropped.
    - `examples/wordfreq.txt` holds the old `// stdin:` text, byte for byte.
- **`fizzbuzz.fe`** is rewritten as `for i in 1..101` with `match (i % 3, i % 5)` and arms `(0, 0)`, `(0, _)`, `(_, 0)` and `_`, printing 1 to 100. The old `tests/run/fizzbuzz.fe` is deleted, and the new file is created, because git can't see a rename in a full rewrite.
- **`shapes.fe`** is the spec §2.1 program, printing `demo: 9.14159`. A three-line loop calls `parse_size` on `"3"`, `"-2"` and `"big"`.
- **`tests/run/wordfreq_missing_file.fe`** has wordfreq's opening, with `// stdin:   examples/no_such_file.txt`. It checks the trim and the `read_file` error on stderr, which the example itself never reaches in the harness.
- **Harness.**
  - `run_files()` returns `tests/run/*.fe` plus `examples/*.fe`. It feeds `run_all` (the plain, tcc and sanitized passes) and `generated_c_is_iso_c11`.
  - `run_one` rejects an example with no `// expect:` block.
  - The module doc comment is updated.
- **Docs.**
  - `examples/README.md`: a table with one row per example, the run command, the note about the repository root, and wordfreq's stdin use.
  - `docs/language/README.md`: a link under "A first program", and the status row flipped.
  - Chapter 11: its `bintree` link points at `examples/`.
  - Root `README.md`: one bullet.

**Files:**
- Modify: `README.md`
- Modify: `crates/ferro_tests/tests/harness.rs`
- Modify: `docs/language/11-boxes.md`
- Modify: `docs/language/README.md`
- Create: `examples/README.md`
- Rename: `tests/run/bintree.fe` → `examples/bintree.fe`
- Create: `examples/fizzbuzz.fe`
- Rename: `tests/run/json_tokenizer.fe` → `examples/json_tokenizer.fe`
- Create: `examples/shapes.fe`
- Rename: `tests/run/wordfreq.fe` → `examples/wordfreq.fe`
- Create: `examples/wordfreq.txt`
- Delete: `tests/run/fizzbuzz.fe`
- Test: `tests/run/wordfreq_missing_file.fe`

**Interfaces:**
- Consumes: Task 2's harness (`Reported`, `matches_annotations`); Plan 4's `read_line`, `read_file`, `split_whitespace`, `for` and tuple patterns.
- Produces:
  - **Harness:** `fn run_files() -> Vec<PathBuf>` (`tests/run` then `examples`), used by `run_all` and `generated_c_is_iso_c11`. `run_one` returns ``Err("<name>: an example needs an `// expect:` block")`` for an example without one.
  - **`examples/`:** `fizzbuzz.fe`, `bintree.fe`, `json_tokenizer.fe`, `wordfreq.fe`, `wordfreq.txt`, `shapes.fe` and `README.md`. Task 5's `bench/run.py` times every `examples/*.fe`, and its definition-of-done section names these files.
  - `tests/run/wordfreq_missing_file.fe`.

- [ ] **Step 1: Write the failing tests**

Everything that moves out of `tests/run/` belongs in this step, because the plan treats files under `tests/` as tests. So does the harness. That means:
- the harness change;
- the renames of `bintree.fe`, `json_tokenizer.fe` and `wordfreq.fe` into `examples/`, with their new contents;
- the deletion of `tests/run/fizzbuzz.fe`;
- the new `tests/run/wordfreq_missing_file.fe`.

The new example files (`fizzbuzz.fe`, `shapes.fe`, `wordfreq.txt`, `README.md`) come in Step 3.

Modify `crates/ferro_tests/tests/harness.rs`:

````diff
diff --git a/crates/ferro_tests/tests/harness.rs b/crates/ferro_tests/tests/harness.rs
index f52f0ac..e2f7cc7 100644
--- a/crates/ferro_tests/tests/harness.rs
+++ b/crates/ferro_tests/tests/harness.rs
@@ -1,7 +1,9 @@
-//! Runs every program in `tests/run` and `tests/fail` (repo root).
+//! Runs every program in `tests/run`, `examples` and `tests/fail` (repo
+//! root).
 //!
-//! `tests/run/*.fe`: compiled and executed. Expected stdout is given by a
-//! comment block at the end of the file:
+//! `tests/run/*.fe` and `examples/*.fe`: compiled and executed, by the same
+//! rules. Expected stdout is given by a comment block at the end of the
+//! file:
 //!
 //! ```text
 //! // expect:
@@ -31,7 +33,8 @@
 //! line 3, and `// warning: W0402 @ 7` a warning on line 7. A column pins
 //! the label's start too: `// error: E0301 @ 8:19` means line 8, column 19
 //! (1-based, counting chars). A file with only warnings compiles.
-//! `tests/run` programs must compile without warnings.
+//! Run programs must compile without warnings, and each example must have
+//! an `// expect:` block.
 
 use std::io::Write;
 use std::path::{Path, PathBuf};
@@ -58,6 +61,14 @@ fn fe_files(dir: &str) -> Vec<PathBuf> {
     files
 }
 
+/// The programs the run passes compile and execute: `tests/run` and the
+/// examples.
+fn run_files() -> Vec<PathBuf> {
+    let mut files = fe_files("tests/run");
+    files.extend(fe_files("examples"));
+    files
+}
+
 fn load(path: &Path) -> SourceFile {
     let name = path.file_name().unwrap().to_string_lossy().into_owned();
     SourceFile::new(name, std::fs::read_to_string(path).unwrap())
@@ -184,10 +195,17 @@ fn matches_annotations(expected: &[Reported], got: &[Reported]) -> bool {
     left.is_empty()
 }
 
-/// Builds and runs one `tests/run` program; `Err` describes the failure.
+/// Builds and runs one run program; `Err` describes the failure.
 fn run_one(path: &Path, out_dir: &Path, sanitize: bool, cc: &Option<String>) -> Result<(), String> {
     let file = load(path);
     let mut expect = parse_expect(&file.text);
+    let example = path.parent().is_some_and(|d| d.ends_with("examples"));
+    if example && !file.text.contains("// expect:") {
+        return Err(format!(
+            "{}: an example needs an `// expect:` block",
+            file.name
+        ));
+    }
     let exe = out_dir.join(path.file_stem().unwrap());
     let opts = BuildOptions {
         sanitize,
@@ -246,10 +264,10 @@ fn run_one(path: &Path, out_dir: &Path, sanitize: bool, cc: &Option<String>) ->
     Ok(())
 }
 
-/// Runs every `tests/run` program, several at a time.
+/// Runs every `tests/run` program and example, several at a time.
 fn run_all(sanitize: bool, cc: Option<String>) {
     let out_dir = ferro_driver::temp_dir("ferro-tests").unwrap();
-    let files = fe_files("tests/run");
+    let files = run_files();
     let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
     let next = std::sync::atomic::AtomicUsize::new(0);
     let failures = std::sync::Mutex::new(vec![]);
@@ -351,7 +369,7 @@ fn run_tests_tcc() {
     run_all(false, Some("tcc".into()));
 }
 
-/// The generated C for every `tests/run` program, and the runtime, must be
+/// The generated C for every run program and example, and the runtime, must be
 /// ISO C11: checked with `-pedantic-errors` (gcc and clang only).
 #[test]
 fn generated_c_is_iso_c11() {
@@ -365,7 +383,7 @@ fn generated_c_is_iso_c11() {
     std::fs::write(dir.join(ferro_runtime::SOURCE_NAME), ferro_runtime::SOURCE).unwrap();
     let mut failures = vec![];
     let mut sources = vec![dir.join(ferro_runtime::SOURCE_NAME)];
-    for path in fe_files("tests/run") {
+    for path in run_files() {
         let file = load(&path);
         let c = match ferro_driver::compile_to_c(&file, false, &mut Timings::default()) {
             Ok(compiled) => compiled.c,
````

Rename `tests/run/bintree.fe` to `examples/bintree.fe` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

```diff
diff --git a/tests/run/bintree.fe b/examples/bintree.fe
similarity index 89%
rename from tests/run/bintree.fe
rename to examples/bintree.fe
index f81b67f..b95b710 100644
--- a/tests/run/bintree.fe
+++ b/examples/bintree.fe
@@ -1,8 +1,14 @@
-// A binary search tree of `int`s: an enum that holds itself through
-// boxes. Insertion by value (consuming the tree) and in place (through
-// `&mut`, with `std.mem.replace`); queries through `&Tree`, recursing
-// into the boxes by passing `&Box[Tree]` bindings where `&Tree` is
-// expected; an in-order walk; and a deep `.clone()`.
+// A binary search tree of `int`s: inserts values, asks questions about
+// the tree, walks it in order, and makes a deep copy.
+//
+// Shows a recursive enum whose nodes hold their children in `Box`es,
+// recursion over `&Tree`, `match` on enum variants, updating a tree in
+// place through `&mut` with `std.mem.replace`, and `.clone()`.
+//
+// Run it from the repository root:
+//
+//     ferro run examples/bintree.fe
+
 type Tree enum {
     Leaf
     Node(left: Box[Tree], val: int, right: Box[Tree])
@@ -120,11 +126,9 @@ fn report(name: char, t: &Tree) {
 
 fn main() {
     var t = Tree.Leaf
-    var i = 0
-    while i < 10 {
+    for i in 0..10 {
         // 0, 7, 4, 1, 8, 5, 2, 9, 6, 3
         t = insert(t, (i * 7) % 10)
-        i += 1
     }
     t = insert(t, 4)
     report('t', &t)
```

Rename `tests/run/json_tokenizer.fe` to `examples/json_tokenizer.fe` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

```diff
diff --git a/tests/run/json_tokenizer.fe b/examples/json_tokenizer.fe
similarity index 91%
rename from tests/run/json_tokenizer.fe
rename to examples/json_tokenizer.fe
index d839837..676fdec 100644
--- a/tests/run/json_tokenizer.fe
+++ b/examples/json_tokenizer.fe
@@ -1,12 +1,14 @@
-// A JSON tokenizer: turns text into a `Vec[Token]`, or an error message
-// that says where the problem is.
+// A JSON tokenizer: splits JSON text into tokens (braces, strings,
+// numbers and so on), or returns an error message that says what went
+// wrong and at which column.
 //
-// Exercises an enum with `String` and `f64` payloads, a struct that holds
-// a `Vec[char]` made by `chars()`, `Result` and `Option` with `?` in the
-// helpers, `match` on chars with ranges and `|`, building strings with
-// `push` and `+`, `parse_float`, `for` loops over the tokens, and the drops
-// of half-built token lists when an error returns early (checked by the
-// sanitizers).
+// Shows an enum whose variants carry data, a struct with methods,
+// `match` on chars with ranges and `|`, `Result` and `Option` with the
+// `?` operator to pass errors up, and building strings piece by piece.
+//
+// Run it from the repository root:
+//
+//     ferro run examples/json_tokenizer.fe
 
 type Token enum {
     LBrace
@@ -27,11 +29,12 @@ type Lexer struct {
     pos: int
 }
 
-// The decimal digits of `n`, which is at least 0.
+// The decimal digits of `n`, which is at least 0. (There is no way to
+// turn an `int` into a `String` yet, so it is done by hand.)
 fn digits(n: int) -> String {
     if n < 10 {
         var s = String.new()
-        s.push((48 + n).as_u8().as_char())
+        s.push((48 + n).as_u8().as_char()) // 48 is the code of '0'
         return s
     }
     digits(n / 10) + digits(n % 10)
```

Rename `tests/run/wordfreq.fe` to `examples/wordfreq.fe` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

```diff
diff --git a/tests/run/wordfreq.fe b/examples/wordfreq.fe
similarity index 64%
rename from tests/run/wordfreq.fe
rename to examples/wordfreq.fe
index f66f586..c606afd 100644
--- a/tests/run/wordfreq.fe
+++ b/examples/wordfreq.fe
@@ -1,13 +1,17 @@
-// Word frequencies: reads text from standard input with `read_line`,
-// counts each word in a `Vec[(String, int)]` found by linear search,
-// sorts the counts by hand and prints the most common words.
+// Word frequencies: reads a text file, counts how often each word is
+// used, and prints the most common words.
 //
-// Exercises `while let` over `read_line`, `split_whitespace`, `to_lower`
-// and `chars`, `for` over ranges, over `&v` and over a `&mut Vec`
-// parameter, tuple patterns in `for`, indexing, `&mut` updates of tuple
-// fields through a loop variable and through `v[i]`, `swap`, `Option`,
-// `std.mem.take`, and the drops of every line, word and count (checked by
-// the sanitizers).
+// Shows `read_file` and its errors, `split_whitespace` and `chars`, a
+// `Vec` of `(String, int)` pairs searched one by one, `for` loops over
+// ranges and vectors, changing vector elements through `&mut`, and
+// `Option`.
+//
+// Run it from the repository root. With no input it counts the sample
+// text in `examples/wordfreq.txt`; to count another file, give its path
+// on standard input:
+//
+//     ferro run examples/wordfreq.fe
+//     echo notes.txt | ferro run examples/wordfreq.fe
 
 // The letters, digits and apostrophes of `word`, in lower case: "THE," is
 // "the" and "don't" stays "don't".
@@ -83,22 +87,45 @@ fn bar(n: int) -> String {
     s
 }
 
+// The number of lines in `text`; a last line without a newline counts
+// too.
+fn count_lines(text: &String) -> int {
+    var n = 0
+    var at_start = true
+    for c in &text.chars() {
+        if at_start {
+            n += 1
+        }
+        at_start = *c == '\n'
+    }
+    n
+}
+
 fn main() {
+    // The file to read: a path given on standard input, or the sample.
+    let path = match read_line() {
+        Some(line) if !line.trim().is_empty() => line.trim(),
+        _ => "examples/wordfreq.txt",
+    }
+    let text = match read_file(&path) {
+        Ok(text) => text,
+        Err(e) => {
+            eprintln("error: {}", e)
+            return
+        }
+    }
+
     var counts: Vec[(String, int)] = Vec.new()
-    var lines = 0
     var words = 0
-    while let Some(line) = read_line() {
-        lines += 1
-        for w in &line.split_whitespace() {
-            let word = normalize(w)
-            if !word.is_empty() {
-                words += 1
-                count(&mut counts, word)
-            }
+    for w in &text.split_whitespace() {
+        let word = normalize(w)
+        if !word.is_empty() {
+            words += 1
+            count(&mut counts, word)
         }
     }
     sort(&mut counts)
-    println("{} lines, {} words, {} distinct", lines, words, counts.len())
+    println("{} lines, {} words, {} distinct", count_lines(&text), words, counts.len())
 
     let top = 5
     for i in 0..top {
@@ -120,24 +147,15 @@ fn main() {
     }
     println("once: {}", once)
 
+    // Look up a few words; the search is case-sensitive.
     for w in &vec["fox", "Fox", "cat"] {
         match find(&counts, w) {
             Some(i) => println("{:?} is number {} with {}", *w, i + 1, counts[i].1),
             None => println("{:?} not found", *w),
         }
     }
-
-    // Upper-case the winner in place, then take the whole list out.
-    counts[0].0 = counts[0].0.to_upper()
-    let all = std.mem.take(&mut counts)
-    println("{:?} {}", all[0], counts.len())
 }
 
-// stdin: The quick brown fox jumps over the lazy dog.
-// stdin: The dog sleeps; the fox runs!
-// stdin:
-// stdin:   A fox, a dog -- and THE end. Don't stop!
-
 // expect:
 // 4 lines, 24 words, 15 distinct
 // 1. the 5 *****
@@ -149,4 +167,3 @@ fn main() {
 // "fox" is number 3 with 3
 // "Fox" not found
 // "cat" not found
-// ("THE", 5) 0
```

Delete `tests/run/fizzbuzz.fe`:

```bash
git rm tests/run/fizzbuzz.fe
```

Create `tests/run/wordfreq_missing_file.fe`:

```ferro
// The start of `examples/wordfreq.fe`, which the harness only runs with
// empty standard input: here the path comes from standard input (spaces
// around it are trimmed), and a file that can't be read is reported on
// stderr with nothing on stdout.

fn main() {
    let path = match read_line() {
        Some(line) if !line.trim().is_empty() => line.trim(),
        _ => "examples/wordfreq.txt",
    }
    let text = match read_file(&path) {
        Ok(text) => text,
        Err(e) => {
            eprintln("error: {}", e)
            return
        }
    }
    println("{} bytes", text.len())
}

// stdin:   examples/no_such_file.txt

// expect-stderr: error: examples/no_such_file.txt: No such file or directory (os error 2)
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `run_tests`, `run_tests_tcc` and `run_tests_sanitized` each fail on one program, `wordfreq.fe` (now in `examples/`). It exits 0 with empty stdout, and its stderr is `error: examples/wordfreq.txt: No such file or directory (os error 2)`, because `wordfreq.txt` arrives in Step 3.

These pass:
- `bintree.fe` and `json_tokenizer.fe`, run from `examples/`;
- `wordfreq_missing_file.fe`;
- `fail_tests`, `read_line_raw_bytes` and `generated_c_is_iso_c11`.

- [ ] **Step 3: Implement**

Add the new example files and the root README bullet. `examples/fizzbuzz.fe` is a new file, because the old `tests/run/fizzbuzz.fe` was deleted in Step 1.

Modify `README.md`:

```diff
diff --git a/README.md b/README.md
index fc47a3b..7dc8a29 100644
--- a/README.md
+++ b/README.md
@@ -15,6 +15,7 @@ Ferro is a compiled programming language for people who like Go's simple syntax
 - Panics with a source location on overflow, division by zero, out-of-bounds indexing, and `unwrap` of `None`/`Err`.
 - Reports errors with a code, the source line, and a hint when a fix is mechanical.
 - Runs programs with `ferro run`, builds them with `ferro build`, and type-checks them without generating code with `ferro check`.
+- Comes with example programs in [`examples/`](examples/README.md).
 
 The [language guide](docs/language/README.md) covers every feature, and the [error reference](docs/language/17-errors.md) explains each error code.
 
```

Create `examples/README.md`:

````markdown
# Examples

Small, complete Ferro programs. Each one starts with a comment that says what it does, and ends with an `// expect:` block that shows its output. The test suite runs every example and checks that output.

| Example | What it shows |
|---|---|
| [`fizzbuzz.fe`](fizzbuzz.fe) | A `for` loop over a range and a `match` on a tuple |
| [`shapes.fe`](shapes.fe) | The program from the design spec: an enum with data, a struct with a method, `match` as an expression, `Result` and `?` |
| [`bintree.fe`](bintree.fe) | A binary search tree: a recursive enum through `Box`, recursion, `&` and `&mut` references, `std.mem.replace`, `.clone()` |
| [`json_tokenizer.fe`](json_tokenizer.fe) | A JSON tokenizer: enums with data, a struct with methods, `match` on chars, `Result` and `Option` with `?`, building strings |
| [`wordfreq.fe`](wordfreq.fe) | Word frequencies in a text file: `read_file`, a `Vec` of `(String, int)` pairs searched one by one, sorting by hand |

Run them from the repository root, because `wordfreq.fe` reads `examples/wordfreq.txt` by that path:

```console
$ ferro run examples/fizzbuzz.fe
1
2
Fizz
...
```

`wordfreq.fe` counts the words of `examples/wordfreq.txt` when standard input is empty. To count another file, give its path on standard input:

```console
$ echo notes.txt | ferro run examples/wordfreq.fe
```

The [language guide](../docs/language/README.md) explains every feature the examples use.
````

Create `examples/fizzbuzz.fe`:

```ferro
// FizzBuzz: prints the numbers from 1 to 100, but "Fizz" for multiples
// of 3, "Buzz" for multiples of 5 and "FizzBuzz" for multiples of both.
//
// Shows a `for` loop over a range and a `match` on a tuple, with `_`
// for the parts that don't matter.
//
// Run it from the repository root:
//
//     ferro run examples/fizzbuzz.fe

fn main() {
    // `1..101` counts from 1 up to, but not including, 101.
    for i in 1..101 {
        match (i % 3, i % 5) {
            (0, 0) => println("FizzBuzz")
            (0, _) => println("Fizz")
            (_, 0) => println("Buzz")
            _ => println("{}", i)
        }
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
// 16
// 17
// Fizz
// 19
// Buzz
// Fizz
// 22
// 23
// Fizz
// Buzz
// 26
// Fizz
// 28
// 29
// FizzBuzz
// 31
// 32
// Fizz
// 34
// Buzz
// Fizz
// 37
// 38
// Fizz
// Buzz
// 41
// Fizz
// 43
// 44
// FizzBuzz
// 46
// 47
// Fizz
// 49
// Buzz
// Fizz
// 52
// 53
// Fizz
// Buzz
// 56
// Fizz
// 58
// 59
// FizzBuzz
// 61
// 62
// Fizz
// 64
// Buzz
// Fizz
// 67
// 68
// Fizz
// Buzz
// 71
// Fizz
// 73
// 74
// FizzBuzz
// 76
// 77
// Fizz
// 79
// Buzz
// Fizz
// 82
// 83
// Fizz
// Buzz
// 86
// Fizz
// 88
// 89
// FizzBuzz
// 91
// 92
// Fizz
// 94
// Buzz
// Fizz
// 97
// 98
// Fizz
// Buzz
```

Create `examples/shapes.fe`:

```ferro
// Shapes: the example program from the Ferro design spec. It adds up the
// areas of the shapes on a canvas, then parses a few sizes.
//
// Shows an enum with data, a struct that owns a `Vec` and a `String`, a
// method that borrows `&self`, `match` as an expression, and a function
// that returns a `Result` and passes errors on with `?`.
//
// Run it from the repository root:
//
//     ferro run examples/shapes.fe

type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
}

type Canvas struct {
    shapes: Vec[Shape]
    name: String
}

impl Canvas {
    fn total_area(&self) -> f64 {
        var sum = 0.0
        for s in &self.shapes {
            sum += match s {
                Circle(r)  => 3.14159 * r * r
                Rect(w, h) => w * h
            }
        }
        sum
    }
}

// A size: a whole number that isn't negative. If `parse_int` fails, `?`
// returns its error.
fn parse_size(s: &String) -> Result[i64, String] {
    let n = s.parse_int()?
    if n < 0 { return Err("negative") }
    Ok(n)
}

fn main() {
    let c = Canvas{ shapes: vec[Circle(1.0), Rect(2.0, 3.0)], name: "demo" }
    println("{}: {}", c.name, c.total_area())

    for text in &vec["3", "-2", "big"] {
        println("{:?} -> {:?}", *text, parse_size(text))
    }
}

// expect:
// demo: 9.14159
// "3" -> Ok(3)
// "-2" -> Err("negative")
// "big" -> Err("invalid digit found in string")
```

Create `examples/wordfreq.txt`:

```text
The quick brown fox jumps over the lazy dog.
The dog sleeps; the fox runs!

  A fox, a dog -- and THE end. Don't stop!
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass. Every `examples/*.fe` (`fizzbuzz.fe`, `bintree.fe`, `json_tokenizer.fe`, `wordfreq.fe`, `shapes.fe`) and `wordfreq_missing_file.fe` pass the plain, tcc and sanitized runs, and `generated_c_is_iso_c11` covers the examples too. By hand, `ferro run examples/wordfreq.fe` from the repository root prints the expected table, and `echo nope.txt | ferro run examples/wordfreq.fe` prints `error: nope.txt: No such file or directory (os error 2)` on stderr.

- [ ] **Step 5: Update the language documentation**

Link the examples from the guide README's "A first program" section, flip its examples status row to Implemented, and point chapter 11's `bintree` link at `examples/bintree.fe`.

Modify `docs/language/11-boxes.md`:

````diff
diff --git a/docs/language/11-boxes.md b/docs/language/11-boxes.md
index 1e1a849..5912781 100644
--- a/docs/language/11-boxes.md
+++ b/docs/language/11-boxes.md
@@ -165,7 +165,7 @@ fn main() {
 }
 ```
 
-When the tree is dropped at the end of `main`, every node is freed with it. [`tests/run/bintree.fe`](../../tests/run/bintree.fe) is a longer version of this program.
+When the tree is dropped at the end of `main`, every node is freed with it. [`examples/bintree.fe`](../../examples/bintree.fe) is a longer version of this program.
 
 ## Patterns and boxes
 
````

Modify `docs/language/README.md`:

````diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 101b37f..e6e83e7 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -25,6 +25,8 @@ $ ferro run fib.fe
 0 1 1 2 3 5 8 13 21 34
 ```
 
+For longer programs, see the [examples](../../examples/README.md): FizzBuzz, a binary search tree, a JSON tokenizer, a word counter and more.
+
 ## Chapters
 
 1. [Lexical structure](01-lexical-structure.md): source files, comments, line breaks, literals, keywords
@@ -74,7 +76,7 @@ $ ferro run fib.fe
 | Debug builds that `gdb` and sanitizers map back to `.fe` lines (`#line`) | Implemented |
 | The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc`, `--color` | Implemented |
 | Coloured diagnostics | Implemented |
-| Example programs in `examples/` | Planned (Plan 5) |
+| Example programs in `examples/` | Implemented |
 | Compile-speed benchmark | Planned (Plan 5) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
````

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: examples/ with fizzbuzz, bintree, json_tokenizer, wordfreq and shapes"
```

---

### Task 5: Compile-speed benchmark and the definition-of-done check

Adds spec §5.5's benchmark and checks off spec §6.

- **`bench/gen.py`** (Python 3, standard library only).
  - Usage: `python3 bench/gen.py [--lines N] [-o PATH]`. The defaults are 50 000 lines and `bench/out/big.fe`; `--lines 0` is a usage error.
  - It is deterministic: `random.Random(5050)`.
  - It rotates four module templates: inventory, prefix-expression parser, bank and word statistics. Each is about 130 lines, with numbered names (`Item7`, `run_7`), until the file reaches N lines. 50 000 gives 50 124 lines in 374 modules.
  - Every module uses:
    - structs with methods;
    - enums with data, and `match`;
    - `Vec` and `String`;
    - `Option` and `Result` with `?`;
    - `for`, `while` and `loop`;
    - `&` and `&mut` parameters;
    - `Box` and `.clone()`.
  - `main` sums every `run_N()` modulo 1e9+7 and prints `checksum N`.
- **`bench/run.py [--lines N] [--no-record]`.**
  - It builds release `ferro` (`cargo build --release -p ferro_driver`) and generates the program.
  - It runs `target/release/ferro check --timings` 5 times and takes the median of each stage.
  - It appends a row to `bench/results.csv` (`date,commit,lines,parse_ms,typecheck_ms,lower_ms,borrowck_ms,drops_ms,total_ms`), writing the header for a new file. `--no-record` skips that.
  - It then times `ferro check` on every `examples/*.fe` as the wall-clock median of 10 runs, and prints `PASS` or `FAIL` per example against 50 ms.
  - It exits 1 only if an example is at or over 50 ms, fails to check, or there are no examples. The benchmark numbers themselves never fail.
- **Recorded data.**
  - `bench/results.csv` holds the header and one row measured on the reference machine: 50 124 lines checked in 344.8 ms.
  - `.gitignore` gains `/bench/out/`.
- **Harness.**
  - `bench_program_checks` runs `gen.py --lines 3000 -o <temp>`.
  - It checks the result through `ferro_driver::check` with no errors or warnings, builds a debug executable, runs it, and expects exit 0 and stdout starting with `checksum `.
  - It skips with a message when `python3` is not on `PATH`.
  - The tcc pass's PATH lookup becomes the shared `on_path(name)`.
- **Docs.**
  - `bench/README.md`: how to run it, the options, the generated program, the CSV columns, and that results are tracked but never fail CI.
  - `docs/language/README.md`: the benchmark status row is flipped, and a new "v0.1 definition of done" section checks off each spec §6 item with how it is verified. It also lists the three parts of the spec not done in v0.1.
  - Root `README.md`: a requirements row for Python 3.

**Files:**
- Modify: `.gitignore`
- Modify: `README.md`
- Create: `bench/README.md`
- Create: `bench/gen.py`
- Create: `bench/results.csv`
- Create: `bench/run.py`
- Modify: `crates/ferro_tests/tests/harness.rs`
- Modify: `docs/language/README.md`

**Interfaces:**
- Consumes: Task 4's `examples/*.fe`; Task 2's `ferro_driver::check` on the big stack; `ferro check --timings`, which prints `<stage> <ms> ms` lines; the harness's `root()`, `load`, `BuildOptions` and `build_executable`.
- Produces:
  - **`bench/gen.py`:** `SEED = 5050`; `module(k, rng) -> str`, `main_fn(count) -> str`, `generate(target) -> str`, `main() -> int`.
  - **`bench/run.py`:** the constants `STAGES = ["parse", "typecheck", "lower", "borrowck", "drops"]`, `BENCH_RUNS = 5`, `EXAMPLE_RUNS = 10` and `BUDGET_MS = 50.0`, and the functions `parse_timings`, `commit`, `benchmark`, `record`, `check_examples` and `main`.
  - **Data:** `bench/results.csv`, `bench/README.md`; `bench/out/` is ignored.
  - **Harness:** `fn on_path(name: &str) -> bool` (used by `run_tests_tcc`); `#[test] fn bench_program_checks()`.

- [ ] **Step 1: Write the failing tests**

The only test change is in the harness: `on_path` and the new `bench_program_checks`. `bench/gen.py` doesn't exist yet, so the new test fails when `python3` is installed.

Modify `crates/ferro_tests/tests/harness.rs`:

```diff
diff --git a/crates/ferro_tests/tests/harness.rs b/crates/ferro_tests/tests/harness.rs
index e2f7cc7..4d45999 100644
--- a/crates/ferro_tests/tests/harness.rs
+++ b/crates/ferro_tests/tests/harness.rs
@@ -35,6 +35,10 @@
 //! (1-based, counting chars). A file with only warnings compiles.
 //! Run programs must compile without warnings, and each example must have
 //! an `// expect:` block.
+//!
+//! `bench_program_checks` generates a small version of the benchmark
+//! program with `bench/gen.py` and checks, builds and runs it; it is
+//! skipped when `python3` is not on `PATH`.
 
 use std::io::Write;
 use std::path::{Path, PathBuf};
@@ -358,11 +362,15 @@ fn run_tests_sanitized() {
     run_all(true, None);
 }
 
+/// Whether an executable called `name` is in a directory on `PATH`.
+fn on_path(name: &str) -> bool {
+    std::env::var_os("PATH")
+        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
+}
+
 #[test]
 fn run_tests_tcc() {
-    let on_path = std::env::var_os("PATH")
-        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("tcc").is_file()));
-    if !on_path {
+    if !on_path("tcc") {
         eprintln!("skipping run_tests_tcc: `tcc` is not on PATH");
         return;
     }
@@ -469,3 +477,53 @@ fn fail_tests() {
         failures.join("\n\n")
     );
 }
+
+/// The benchmark generator's program, at 3000 lines: it must check with no
+/// errors or warnings, build, and run to exit 0.
+#[test]
+fn bench_program_checks() {
+    if !on_path("python3") {
+        eprintln!("skipping bench_program_checks: `python3` is not on PATH");
+        return;
+    }
+    let dir = ferro_driver::temp_dir("ferro-bench").unwrap();
+    let path = dir.join("bench.fe");
+    let status = Command::new("python3")
+        .arg(root().join("bench/gen.py"))
+        .args(["--lines", "3000", "-o"])
+        .arg(&path)
+        .stderr(Stdio::null())
+        .status()
+        .unwrap();
+    assert!(status.success(), "bench/gen.py failed");
+    let file = load(&path);
+    match ferro_driver::check(&file, &mut Timings::default()) {
+        Ok(fe) => assert!(
+            fe.warnings.is_empty(),
+            "unexpected warnings:\n{}",
+            ferro_driver::render_diagnostics(&fe.warnings, &file)
+        ),
+        Err(d) => panic!(
+            "failed to check:\n{}",
+            ferro_driver::render_diagnostics(&d, &file)
+        ),
+    }
+    let exe = dir.join("bench");
+    let opts = BuildOptions {
+        sanitize: false,
+        release: false,
+        cc: None,
+    };
+    if let Err(e) = ferro_driver::build_executable(&file, &exe, &opts, &mut Timings::default()) {
+        panic!("bench.fe failed to build: {e:?}");
+    }
+    let output = Command::new(&exe).output().unwrap();
+    let _ = std::fs::remove_dir_all(&dir);
+    let stdout = String::from_utf8_lossy(&output.stdout);
+    assert!(
+        output.status.success() && stdout.starts_with("checksum "),
+        "bench.fe: exit {:?}, stdout:\n{stdout}\nstderr:\n{}",
+        output.status.code(),
+        String::from_utf8_lossy(&output.stderr)
+    );
+}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `bench_program_checks` fails with `bench/gen.py failed`: python3 exits with an error because the script is missing. Without `python3` on `PATH`, it prints `skipping bench_program_checks` instead and nothing fails. All other harness tests pass.

- [ ] **Step 3: Implement**

Add `bench/` and the `.gitignore` line, and the Python 3 row to the root README's requirements table. Run `python3 bench/run.py` once to check it works; it appends a row for your machine, so either keep that row or restore `results.csv` to the version shown here.

Modify `.gitignore`:

```diff
diff --git a/.gitignore b/.gitignore
index 1c5e926..65ad10f 100644
--- a/.gitignore
+++ b/.gitignore
@@ -1,2 +1,3 @@
 /target
 *.c.out
+/bench/out/
```

Modify `README.md`:

```diff
diff --git a/README.md b/README.md
index 7dc8a29..c5b73f8 100644
--- a/README.md
+++ b/README.md
@@ -29,6 +29,7 @@ The [language guide](docs/language/README.md) covers every feature, and the [err
 | Rust toolchain (`cargo`) | 1.85 or newer (edition 2024) | Building the compiler |
 | C compiler, `cc` (gcc or clang) | Any C11 compiler | Compiling the generated C. Required. |
 | `tcc` | Any | Optional. It makes debug builds faster and is used automatically when it is on `PATH`. |
+| Python 3 | Any | Optional. Only for the benchmark in [`bench/`](bench/README.md). |
 
 ### Steps
 
```

Create `bench/README.md`:

````markdown
# Compile-speed benchmark

This directory measures how fast `ferro check` is on a large program, and checks the 50 ms budget from the v0.1 [definition of done](../docs/language/README.md#v01-definition-of-done). It needs Python 3 and nothing beyond its standard library.

## Running it

From the repository root:

```console
$ python3 bench/run.py
```

The script does three things:

1. It builds `ferro` in release mode with `cargo build --release -p ferro_driver`.
2. It generates a program of about 50 000 lines with `gen.py` and writes it to `bench/out/big.fe`. It runs `ferro check --timings` on that program 5 times, prints the median time of each compiler stage, and appends them as a row to `results.csv`.
3. It times `ferro check` on every `examples/*.fe`, taking the median wall-clock time of 10 runs. It prints `PASS` or `FAIL` for each against the 50 ms budget. The script exits with 1 if any example takes 50 ms or more, or doesn't check.

| Option | Meaning |
|---|---|
| `--lines N` | Generate a program of about `N` lines instead of 50 000. |
| `--no-record` | Don't append the result to `results.csv`. |

## The generated program

`python3 bench/gen.py [--lines N] [-o PATH]` writes the program on its own. It repeats modules of 100 to 150 lines, numbering their names (`Item7`, `run_7`), until the program reaches the line count. Four kinds of module take turns: an inventory, an expression parser, a bank and word statistics. Each one uses:

- structs with methods;
- enums with data, and `match`;
- `Vec` and `String`;
- `Option` and `Result` with `?`;
- `for`, `while` and `loop`;
- `&` and `&mut` parameters;
- `Box` and `.clone()`.

The constants in each module come from a random generator with a fixed seed, so the same arguments always give the same file. `main` calls every module and prints a checksum, so `ferro run bench/out/big.fe` works too, but compiling 50 000 lines of C takes a few minutes.

The test harness runs `gen.py --lines 3000` and checks that the result compiles with no errors or warnings, builds, and runs. It skips that test if `python3` isn't on `PATH`.

## Results

`results.csv` has one row per recorded run:

| Column | Meaning |
|---|---|
| `date` | When the run finished, in UTC (ISO 8601) |
| `commit` | The short commit SHA, with `+dirty` if the working tree had changes |
| `lines` | The number of lines in the generated program |
| `parse_ms` … `drops_ms` | The median time of each stage that `ferro check` runs: parse, typecheck, lower, borrowck and drops |
| `total_ms` | The median total of those stages |

The results are tracked over time to spot regressions. They don't fail CI, because timings depend on the machine ([spec §5.5](../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md)). Only the 50 ms check on the examples gives the script a failing exit status.
````

Create `bench/gen.py`:

```python
#!/usr/bin/env python3
"""Generates a large, realistic Ferro program for the compile-speed benchmark.

    python3 bench/gen.py [--lines N] [-o PATH]

The program is built from modules of 100 to 150 lines each, repeated with
numbered names (`Item7`, `run_7`) until it has at least N lines (default
50 000). There are four kinds of module, used in turn, and each copy gets
its own constants, so no two modules are identical. Together they use
structs with methods, enums with data and `match`, `Vec` and `String`
operations, `Option` and `Result` with `?`, `for`, `while` and `loop`,
`&` and `&mut` parameters, `Box`, and moves with `.clone()`.

`main` calls every module's `run_N` and prints one checksum. The output
is deterministic: the same arguments always give the same file, and the
program passes `ferro check` without errors or warnings.
"""

import argparse
import random
import sys
from pathlib import Path
from string import Template

SEED = 5050
DEFAULT_LINES = 50_000
DEFAULT_OUT = Path(__file__).resolve().parent / "out" / "big.fe"

# An inventory: a struct holding a `Vec` of structs with an enum field,
# a linear search returning `Option`, and parsing with `Result` and `?`.
INVENTORY = Template("""\
// Module $k: an inventory of items.

type Kind$k enum {
    Tool(weight: int)
    Food(calories: int, label: String)
    Empty
}

type Item$k struct {
    name: String
    qty: int
    kind: Kind$k
}

impl Item$k {
    fn new(name: String, qty: int, kind: Kind$k) -> Item$k {
        Item$k { name: name, qty: qty, kind: kind }
    }

    // A score that looks at the kind through `&self`.
    fn score(&self) -> int {
        let base = match &self.kind {
            Kind$k.Tool(w) => w * $a,
            Kind$k.Food(c, label) => c + label.len(),
            Kind$k.Empty => $b,
        }
        base * self.qty + self.name.len()
    }

    fn restock(&mut self, n: int) {
        self.qty += n
    }
}

type Store$k struct {
    items: Vec[Item$k]
    log: String
}

impl Store$k {
    fn new() -> Store$k {
        Store$k { items: Vec.new(), log: String.new() }
    }

    fn add(&mut self, item: Item$k) {
        self.log += item.name.clone()
        self.log.push(';')
        self.items.push(item)
    }

    // The index of the first item called `name`.
    fn find(&self, name: &String) -> Option[int] {
        var i = 0
        while i < self.items.len() {
            if self.items[i].name == *name {
                return Some(i)
            }
            i += 1
        }
        None
    }

    fn total(&self) -> int {
        var sum = 0
        for item in &self.items {
            sum += item.score()
        }
        sum
    }
}

fn parse_qty$k(text: &String) -> Result[int, String] {
    let n = text.trim().parse_int()?
    if n < 0 {
        return Err("negative quantity")
    }
    Ok(n * $c)
}

// Adds each amount to every item; stops at the first bad amount.
fn restock_all$k(store: &mut Store$k, amounts: &Vec[String]) -> Result[int, String] {
    var added = 0
    for text in amounts {
        let n = parse_qty$k(text)?
        for item in &mut store.items {
            item.restock(n)
        }
        added += n
    }
    Ok(added)
}

fn lookup$k(store: &Store$k, name: &String) -> Option[int] {
    let i = store.find(name)?
    Some(store.items[i].qty)
}

fn run_$k() -> int {
    var store = Store$k.new()
    let first = Item$k.new("$w1", $d, Kind$k.Tool($e))
    let backup = first.clone()
    store.add(first)
    store.add(Item$k.new("$w2", $f, Kind$k.Food($g, "$w3")))
    store.add(Item$k.new("$w3", 1, Kind$k.Empty))
    let boxed = Box.new(backup)
    store.add(Box.into_inner(boxed))
    var check = store.total()
    match restock_all$k(&mut store, &vec["$h", " 2 "]) {
        Ok(n) => check += n,
        Err(e) => check += e.len(),
    }
    match restock_all$k(&mut store, &vec["1", "x$h"]) {
        Ok(n) => check += n,
        Err(e) => check += e.len(),
    }
    check += lookup$k(&store, &"$w2").unwrap_or(0)
    check += lookup$k(&store, &"$w4").unwrap_or($i)
    var countdown = $j
    loop {
        if countdown == 0 {
            break
        }
        check += countdown % 7
        countdown -= 1
    }
    check + store.log.len()
}
""")

# An arithmetic expression tree: a recursive enum through `Box`, a parser
# struct over `split_whitespace`, recursion through `&` and by value.
EXPR = Template("""\
// Module $k: prefix arithmetic expressions.

type Expr$k enum {
    Num(v: int)
    Add(l: Box[Expr$k], r: Box[Expr$k])
    Mul(l: Box[Expr$k], r: Box[Expr$k])
    Neg(e: Box[Expr$k])
}

fn eval$k(e: &Expr$k) -> int {
    match e {
        Expr$k.Num(v) => v,
        Expr$k.Add(l, r) => (eval$k(l) + eval$k(r)) % $m,
        Expr$k.Mul(l, r) => (eval$k(l) * eval$k(r)) % $m,
        Expr$k.Neg(x) => 0 - eval$k(x),
    }
}

fn size$k(e: &Expr$k) -> int {
    match e {
        Expr$k.Num(_) => 1,
        Expr$k.Add(l, r) | Expr$k.Mul(l, r) => size$k(l) + size$k(r) + 1,
        Expr$k.Neg(x) => size$k(x) + 1,
    }
}

// The leftmost number, negated under each `-` on the way down.
fn leftmost$k(e: &Expr$k) -> Option[int] {
    match e {
        Expr$k.Num(v) => Some(v),
        Expr$k.Add(l, _) | Expr$k.Mul(l, _) => leftmost$k(l),
        Expr$k.Neg(x) => {
            let v = leftmost$k(x)?
            Some(0 - v)
        }
    }
}

// Folds `- n` into a number; takes the tree and returns a new one.
fn fold$k(e: Expr$k) -> Expr$k {
    match e {
        Expr$k.Neg(x) => match Box.into_inner(x) {
            Expr$k.Num(v) => Expr$k.Num(0 - v),
            other => Expr$k.Neg(Box.new(fold$k(other))),
        },
        Expr$k.Add(l, r) => {
            let a = fold$k(Box.into_inner(l))
            let b = fold$k(Box.into_inner(r))
            Expr$k.Add(Box.new(a), Box.new(b))
        }
        Expr$k.Mul(l, r) => {
            let a = fold$k(Box.into_inner(l))
            let b = fold$k(Box.into_inner(r))
            Expr$k.Mul(Box.new(a), Box.new(b))
        }
        other => other,
    }
}

type Parser$k struct {
    words: Vec[String]
    pos: int
}

impl Parser$k {
    fn new(text: &String) -> Parser$k {
        Parser$k { words: text.split_whitespace(), pos: 0 }
    }

    fn next(&mut self) -> Option[String] {
        if self.pos >= self.words.len() {
            return None
        }
        self.pos += 1
        Some(self.words[self.pos - 1].clone())
    }

    // `+ a b`, `* a b`, `- a`, or a number.
    fn expr(&mut self) -> Result[Expr$k, String] {
        let word = match self.next() {
            Some(w) => w,
            None => return Err("unexpected end"),
        }
        if word == "+" || word == "*" {
            let l = self.expr()?
            let r = self.expr()?
            if word == "+" {
                return Ok(Expr$k.Add(Box.new(l), Box.new(r)))
            }
            return Ok(Expr$k.Mul(Box.new(l), Box.new(r)))
        }
        if word == "-" {
            let e = self.expr()?
            return Ok(Expr$k.Neg(Box.new(e)))
        }
        let v = word.parse_int()?
        Ok(Expr$k.Num(v))
    }
}

fn parse$k(text: &String) -> Result[Expr$k, String] {
    var p = Parser$k.new(text)
    p.expr()
}

fn run_$k() -> int {
    let texts = vec["+ $a * $b $c", "* - $d + $e $f", "- + $g", "+ $h $w1", "$i"]
    var check = 0
    var i = 0
    while i < texts.len() {
        match parse$k(&texts[i]) {
            Ok(e) => {
                let copy = e.clone()
                let folded = fold$k(e)
                check += eval$k(&folded) + eval$k(&copy) + size$k(&folded)
                check += leftmost$k(&copy).unwrap_or(0)
            }
            Err(msg) => check += msg.len(),
        }
        i += 1
    }
    var tree = Expr$k.Num($j)
    for n in 0..$n {
        tree = Expr$k.Add(Box.new(tree), Box.new(Expr$k.Num(n)))
    }
    check += eval$k(&tree) + size$k(&tree)
    var stack = vec[$a, $b, $c]
    loop {
        match stack.pop() {
            Some(v) => check += v,
            None => break,
        }
    }
    if check < 0 {
        check = 0 - check
    }
    check
}
""")

# A bank: accounts in a `Vec`, operations as an enum, `&mut self` methods
# that return `Result`, `?` to stop a transfer half way, and `Option`.
BANK = Template("""\
// Module $k: bank accounts and transfers.

type Account$k struct {
    owner: String
    balance: int
    history: Vec[int]
}

type Op$k enum {
    Deposit(amount: int)
    Withdraw(amount: int)
    Transfer(to: int, amount: int)
    Rename(owner: String)
}

impl Account$k {
    fn open(owner: String, balance: int) -> Account$k {
        Account$k { owner: owner, balance: balance, history: vec[balance] }
    }

    // Adds `amount` (which may be negative) unless the balance would go
    // below zero.
    fn apply(&mut self, amount: int) -> Result[int, String] {
        if self.balance + amount < 0 {
            return Err("insufficient funds for " + self.owner.clone())
        }
        self.balance += amount
        self.history.push(amount)
        Ok(self.balance)
    }

    fn largest(&self) -> Option[int] {
        if self.history.is_empty() {
            return None
        }
        var best = self.history[0]
        for h in &self.history {
            if *h > best {
                best = *h
            }
        }
        Some(best)
    }
}

type Bank$k struct {
    accounts: Vec[Account$k]
    failures: int
}

impl Bank$k {
    fn perform(&mut self, from: int, op: &Op$k) -> Result[int, String] {
        match op {
            Op$k.Deposit(a) => self.accounts[from].apply(a),
            Op$k.Withdraw(a) => self.accounts[from].apply(0 - a),
            Op$k.Transfer(to, a) => {
                self.accounts[from].apply(0 - a)?
                self.accounts[to].apply(a)
            }
            Op$k.Rename(name) => {
                self.accounts[from].owner = name.clone()
                Ok(0)
            }
        }
    }

    fn run_all(&mut self, ops: &Vec[(int, Op$k)]) -> int {
        var total = 0
        for entry in ops {
            match self.perform(entry.0, &entry.1) {
                Ok(b) => total += b,
                Err(e) => {
                    self.failures += 1
                    total += e.len()
                }
            }
        }
        total
    }
}

fn richest$k(bank: &Bank$k) -> Option[String] {
    var best: Option[int] = None
    var i = 0
    while i < bank.accounts.len() {
        let better = match best {
            None => true,
            Some(j) => bank.accounts[i].balance > bank.accounts[j].balance,
        }
        if better {
            best = Some(i)
        }
        i += 1
    }
    let j = best?
    Some(bank.accounts[j].owner.clone())
}

fn run_$k() -> int {
    var bank = Bank$k { accounts: Vec.new(), failures: 0 }
    bank.accounts.push(Account$k.open("$w1", $a))
    bank.accounts.push(Account$k.open("$w2", $b))
    let boxed = Box.new(Account$k.open("$w3", $c))
    bank.accounts.push(Box.into_inner(boxed))
    let ops = vec[
        (0, Op$k.Deposit($d)),
        (1, Op$k.Withdraw($e)),
        (2, Op$k.Transfer(0, $f)),
        (0, Op$k.Transfer(1, $g)),
        (1, Op$k.Rename("$w4")),
        (2, Op$k.Withdraw($h)),
    ]
    var check = bank.run_all(&ops)
    check += bank.failures * $i
    for acc in &bank.accounts {
        check += acc.largest().unwrap_or(0) + acc.history.len()
    }
    loop {
        match bank.accounts[0].apply(0 - $n) {
            Ok(_) => check += 1,
            Err(_) => break,
        }
    }
    match richest$k(&bank) {
        Some(name) => check += name.len(),
        None => check += 1,
    }
    check % $m
}
""")

# Word statistics: a `Vec[(String, int)]` with linear search, `chars`,
# `match` on chars with ranges, `std.mem.take` and `std.mem.swap`.
WORDS = Template("""\
// Module $k: word statistics.

type Class$k enum {
    Short
    Long(len: int)
    Numeric(value: int)
}

type Stats$k struct {
    counts: Vec[(String, int)]
    vowels: int
    digits: int
}

fn classify$k(word: &String) -> Class$k {
    match word.parse_int() {
        Ok(v) => return Class$k.Numeric(v),
        Err(_) => {}
    }
    if word.len() <= $a {
        Class$k.Short
    } else {
        Class$k.Long(word.len())
    }
}

impl Stats$k {
    fn new() -> Stats$k {
        Stats$k { counts: Vec.new(), vowels: 0, digits: 0 }
    }

    // Counts one use of `word`.
    fn add(&mut self, word: String) {
        for c in &word.chars() {
            match *c {
                'a' | 'e' | 'i' | 'o' | 'u' => self.vowels += 1,
                '0'..='9' => self.digits += 1,
                _ => {}
            }
        }
        for entry in &mut self.counts {
            if entry.0 == word {
                entry.1 += 1
                return
            }
        }
        self.counts.push((word, 1))
    }

    fn most_common(&self) -> Option[(String, int)] {
        if self.counts.is_empty() {
            return None
        }
        var best = 0
        for i in 1..self.counts.len() {
            if self.counts[i].1 > self.counts[best].1 {
                best = i
            }
        }
        Some(self.counts[best].clone())
    }
}

fn sum_numbers$k(words: &Vec[String]) -> Result[int, String] {
    var sum = 0
    for w in words {
        sum += w.parse_int()?
    }
    Ok(sum)
}

fn top_weight$k(stats: &Stats$k) -> Option[int] {
    let top = stats.most_common()?
    Some(top.0.len() * top.1)
}

fn score$k(words: &Vec[String]) -> int {
    var score = 0
    for w in words {
        score += match classify$k(w) {
            Class$k.Short => 1,
            Class$k.Long(n) => n * $b,
            Class$k.Numeric(v) => v % $c,
        }
    }
    score
}

fn shout$k(words: &mut Vec[String]) -> String {
    var out = String.new()
    for w in words {
        let taken = std.mem.take(w)
        out += taken.to_upper()
        out.push(' ')
        *w = taken
    }
    out.trim()
}

fn run_$k() -> int {
    let text = "$w1 $w2 $w3 $h $w1 $w4 $w2 $w1 $i"
    var words = text.split_whitespace()
    var stats = Stats$k.new()
    for w in &words {
        stats.add(w.clone())
    }
    var check = score$k(&words) + stats.vowels * $d + stats.digits
    check += top_weight$k(&stats).unwrap_or(0)
    match sum_numbers$k(&words) {
        Ok(n) => check += n % $c,
        Err(e) => check += e.len(),
    }
    check += sum_numbers$k(&vec["$h", "$i"]).unwrap_or(0)
    let first = Box.new(words[0].clone())
    check += Box.into_inner(first).len()
    var loud = shout$k(&mut words)
    var quiet = "$w4"
    std.mem.swap(&mut loud, &mut quiet)
    check += loud.len() + quiet.len() + words.len()
    var n = $e
    loop {
        if n == 1 {
            break
        }
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
        check += 1
    }
    var i = 0
    while i < stats.counts.len() {
        check += stats.counts[i].1 * i
        i += 1
    }
    check
}
""")

KINDS = [INVENTORY, EXPR, BANK, WORDS]

WORDS_POOL = [
    "anvil", "barley", "cedar", "dune", "ember", "fjord", "garnet", "harbor",
    "iris", "juniper", "kelp", "lantern", "meadow", "nectar", "orchid",
    "pebble", "quartz", "raven", "saffron", "thistle", "umber", "velvet",
    "willow", "yarrow", "zephyr",
]

MODULUS = 1_000_000_007


def module(k: int, rng: random.Random) -> str:
    """The source of module `k`, with constants drawn from `rng`."""
    words = rng.sample(WORDS_POOL, 4)
    values = {
        "k": k,
        "a": rng.randint(2, 9),
        "b": rng.randint(2, 40),
        "c": rng.randint(2, 30),
        "d": rng.randint(1, 50),
        "e": rng.randint(5, 60),
        "f": rng.randint(1, 50),
        "g": rng.randint(10, 500),
        "h": rng.randint(1, 99),
        "i": rng.randint(1, 999),
        "j": rng.randint(5, 40),
        "m": rng.choice([10007, 65521, 1000003]),
        "n": rng.randint(4, 12),
        "w1": words[0],
        "w2": words[1],
        "w3": words[2],
        "w4": words[3],
    }
    return KINDS[k % len(KINDS)].substitute(values)


def main_fn(count: int) -> str:
    lines = ["fn main() {", "    var sum = 0"]
    for k in range(count):
        lines.append(f"    sum = (sum + run_{k}()) % {MODULUS}")
    lines.append('    println("checksum {}", sum)')
    lines.append("}")
    return "\n".join(lines) + "\n"


def generate(target: int) -> str:
    """A program with at least `target` lines (and at least one module)."""
    rng = random.Random(SEED)
    header = (
        "// Generated by bench/gen.py: a benchmark program for `ferro check`.\n"
        "// Do not edit; run `python3 bench/gen.py` again instead.\n"
    )
    parts = [header]
    lines = header.count("\n")
    count = 0
    while count == 0 or lines + count + 4 < target:
        text = "\n" + module(count, rng)
        parts.append(text)
        lines += text.count("\n")
        count += 1
    parts.append("\n" + main_fn(count))
    return "".join(parts)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lines", type=int, default=DEFAULT_LINES,
                        help=f"minimum number of lines (default {DEFAULT_LINES})")
    parser.add_argument("-o", dest="out", type=Path, default=DEFAULT_OUT,
                        help="output path (default bench/out/big.fe)")
    args = parser.parse_args()
    if args.lines < 1:
        parser.error("--lines must be at least 1")
    text = generate(args.lines)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text)
    print(f"wrote {args.out} ({text.count(chr(10))} lines)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

Create `bench/results.csv`:

```
date,commit,lines,parse_ms,typecheck_ms,lower_ms,borrowck_ms,drops_ms,total_ms
2026-12-24T01:53:22Z,b9c6be7+dirty,50124,36.4,105.9,63.0,59.9,76.5,344.8
```

Create `bench/run.py`:

```python
#!/usr/bin/env python3
"""Runs the compile-speed benchmark and the v0.1 definition-of-done check.

    python3 bench/run.py [--lines N] [--no-record]

1. Builds `ferro` in release mode.
2. Generates a program of about N lines (default 50 000) with `gen.py`,
   runs `ferro check --timings` on it 5 times, prints the median time of
   each stage, and appends them as one row to `bench/results.csv`
   (unless `--no-record` is given).
3. Times `ferro check` on every `examples/*.fe` (the median wall-clock
   time of 10 runs) and compares it with the 50 ms budget of the
   definition of done.

Exits with 1 if an example fails to check or takes 50 ms or more, and 0
otherwise. The benchmark itself never fails: its numbers are tracked over
time, not judged.
"""

import argparse
import csv
import datetime
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH = ROOT / "bench"
FERRO = ROOT / "target" / "release" / "ferro"
BIG = BENCH / "out" / "big.fe"
RESULTS = BENCH / "results.csv"

STAGES = ["parse", "typecheck", "lower", "borrowck", "drops"]
COLUMNS = ["date", "commit", "lines"] + [f"{s}_ms" for s in STAGES] + ["total_ms"]
BENCH_RUNS = 5
EXAMPLE_RUNS = 10
BUDGET_MS = 50.0


def run(cmd: list, **kwargs) -> subprocess.CompletedProcess:
    """Runs `cmd` in the repository root; exits if it fails."""
    result = subprocess.run(cmd, cwd=ROOT, text=True, **kwargs)
    if result.returncode != 0:
        sys.exit(f"`{' '.join(map(str, cmd))}` failed with exit {result.returncode}:\n"
                 f"{result.stderr or ''}")
    return result


def parse_timings(stderr: str) -> dict:
    """The stage times, in ms, from the output of `--timings`."""
    times = {}
    for line in stderr.splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[2] == "ms":
            times[parts[0]] = float(parts[1])
    return times


def commit() -> str:
    """The short SHA of HEAD, with `+dirty` if the tree has changes."""
    sha = run(["git", "rev-parse", "--short", "HEAD"], capture_output=True).stdout.strip()
    dirty = run(["git", "status", "--porcelain"], capture_output=True).stdout.strip()
    return sha + "+dirty" if dirty else sha


def benchmark(lines: int) -> dict:
    """Median `ferro check --timings` stage times on the generated program."""
    run([sys.executable, str(BENCH / "gen.py"), "--lines", str(lines), "-o", str(BIG)])
    actual = BIG.read_text().count("\n")
    samples = []
    for _ in range(BENCH_RUNS):
        result = run([str(FERRO), "check", "--timings", str(BIG)], capture_output=True)
        samples.append(parse_timings(result.stderr))
    medians = {s: statistics.median(t[s] for t in samples) for s in STAGES + ["total"]}
    print(f"\nferro check on {BIG.relative_to(ROOT)} ({actual} lines), "
          f"median of {BENCH_RUNS} runs:")
    for stage in STAGES + ["total"]:
        print(f"{stage:>10}  {medians[stage]:>9.1f} ms")
    row = {
        "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit": commit(),
        "lines": actual,
    }
    for stage in STAGES:
        row[f"{stage}_ms"] = f"{medians[stage]:.1f}"
    row["total_ms"] = f"{medians['total']:.1f}"
    return row


def record(row: dict) -> None:
    """Appends `row` to `results.csv`, writing the header for a new file."""
    new = not RESULTS.exists() or RESULTS.stat().st_size == 0
    with RESULTS.open("a", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=COLUMNS, lineterminator="\n")
        if new:
            writer.writeheader()
        writer.writerow(row)
    print(f"recorded in {RESULTS.relative_to(ROOT)}")


def check_examples() -> bool:
    """Times `ferro check` on each example; whether all are within budget."""
    examples = sorted((ROOT / "examples").glob("*.fe"))
    if not examples:
        print("\nno examples/*.fe found: the definition of done can't be checked")
        return False
    print(f"\nferro check on each example, median wall-clock time of {EXAMPLE_RUNS} runs "
          f"(budget {BUDGET_MS:.0f} ms):")
    ok = True
    for path in examples:
        name = path.relative_to(ROOT)
        times = []
        status = None
        for _ in range(EXAMPLE_RUNS):
            start = time.perf_counter()
            result = subprocess.run([str(FERRO), "check", str(name)], cwd=ROOT,
                                    capture_output=True, text=True)
            times.append((time.perf_counter() - start) * 1000.0)
            if result.returncode != 0:
                status = "FAIL (does not check)"
                break
        ms = statistics.median(times)
        if status is None:
            status = "PASS" if ms < BUDGET_MS else "FAIL"
        ok = ok and status == "PASS"
        print(f"  {str(name):<28} {ms:>7.1f} ms  {status}")
    print("PASS: every example checks in under 50 ms" if ok
          else "FAIL: an example is over budget or does not check")
    return ok


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lines", type=int, default=50_000,
                        help="size of the generated program (default 50000)")
    parser.add_argument("--no-record", action="store_true",
                        help="don't append the result to bench/results.csv")
    args = parser.parse_args()
    run(["cargo", "build", "--release", "-p", "ferro_driver"])
    row = benchmark(args.lines)
    if not args.no_record:
        record(row)
    return 0 if check_examples() else 1


if __name__ == "__main__":
    sys.exit(main())
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `bench_program_checks` (about 6 s; skipped with a message if `python3` is missing). By hand, `python3 bench/gen.py` run twice gives identical files, and `python3 bench/run.py --no-record` prints the stage medians and `PASS` for all five examples, then exits 0.

- [ ] **Step 5: Update the language documentation**

Flip the guide README's benchmark row to Implemented, with a link to `bench/`. Then add the "v0.1 definition of done" section: the examples and how the harness runs them, the fail tests for each code from E0301 to E0306, plus E0310 and E0401, the three run passes, `bench/run.py` for the 50 ms budget, cc and clang builds, and the three parts of the spec not done in v0.1.

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index e6e83e7..e05409b 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -77,12 +77,40 @@ For longer programs, see the [examples](../../examples/README.md): FizzBuzz, a b
 | The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc`, `--color` | Implemented |
 | Coloured diagnostics | Implemented |
 | Example programs in `examples/` | Implemented |
-| Compile-speed benchmark | Planned (Plan 5) |
+| Compile-speed benchmark in [`bench/`](../../bench/README.md) | Implemented |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
 | Goroutines and channels | Planned (v0.4) |
 | Native backend (debug builds faster than `go build`) | Planned (v0.5) |
 
+## v0.1 definition of done
+
+Section 6 of the [design spec](../superpowers/specs/2026-12-08-ferro-v0.1-design.md#6-v01-definition-of-done) lists what v0.1 needs before it is finished. Each item, and how it is checked:
+
+- [x] **The example programs compile and print what they should.** [`examples/`](../../examples/) holds `fizzbuzz.fe`, `bintree.fe` (`Box`, recursion, enums), `json_tokenizer.fe` (enums, `match`, `Result`, `?`), `wordfreq.fe` (a `Vec` of `(String, int)` with linear search, `read_file`) and `shapes.fe`. The test harness (`cargo test -p ferro_tests`) builds and runs each one and compares its output with the `// expect:` block at the end of the file.
+- [x] **Each ownership rule, and E0401, has a fail test.** The harness checks that every file in `tests/fail/` produces exactly the errors its `// error:` comments list. Among them:
+
+  | Code | Fail tests |
+  |---|---|
+  | E0301 | `move_errors.fe`, `move_exits.fe`, `box_moves.fe`, `for_use_after_move.fe` |
+  | E0302 | `method_errors.fe`, `reference_errors.fe`, `mut_behind_shared_ref.fe` |
+  | E0303 | `alias_errors.fe`, `alias_non_place.fe`, `compound_assign_alias.fe` |
+  | E0304 | `alias_errors.fe`, `for_borrows.fe`, `option_moves.fe` |
+  | E0305 | `move_out_errors.fe`, `option_moves.fe` |
+  | E0306 | `move_out_errors.fe`, `box_errors.fe`, `vec_moves.fe` |
+  | E0310 | `reference_errors.fe`, `box_errors.fe`, `vec_errors.fe` |
+  | E0401 | `exhaustiveness.fe`, `option_exhaustiveness.fe` |
+
+- [x] **Every run test passes, and stays clean under ASan and UBSan.** The harness builds and runs every program in `tests/run/` and `examples/` in three passes: a plain debug build, a debug build with `tcc` (skipped when `tcc` isn't installed), and a build with `-fsanitize=address,undefined`, where any sanitizer report fails the test.
+- [x] **`ferro check` takes under 50 ms on each example.** `python3 bench/run.py` times `ferro check` on every `examples/*.fe` and prints `PASS` or `FAIL` against the budget. See [`bench/`](../../bench/README.md).
+- [x] **`ferro run examples/*.fe` works on Linux x86-64 with `cc`.** The sanitized pass always builds with `cc`, and so does the plain pass when `tcc` isn't installed. `CC=clang cargo test -p ferro_tests` runs every pass again with clang. `ferro run` builds a program the same way and then runs it.
+
+Three parts of the spec are not done in v0.1, by choice:
+
+- **Driver errors have no code.** Errors about the command line or an unreadable file (`error: cannot read ...`) are not diagnostics about a program, so they have no `E` code.
+- **No `insta` snapshot tests.** The spec's section 5 suggests snapshot tests for the lexer and parser. Ferro uses no third-party crates, so those stages have ordinary unit tests that compare against expected values written out in the test.
+- **One type error skips all borrow checking.** The spec skips borrow checking only for functions that failed to type-check. Ferro skips it for the whole program when any function has a type error, so ownership errors show up after the type errors are fixed.
+
 ## Roadmap
 
 See §7 of the [design spec](../superpowers/specs/2026-12-08-ferro-v0.1-design.md#7-roadmap-beyond-this-spec).
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat(bench): compile-speed benchmark and definition-of-done check"
```

---

## Done criteria for Plan 5

- [ ] All five tasks are committed, each with its tests and docs.
- [ ] `cargo test --workspace` passes. That covers:
  - run tests and examples under cc and, if installed, tcc;
  - sanitized runs with no reports;
  - fail tests with their columns;
  - `bench_program_checks` (when `python3` is on `PATH`);
  - the driver tests `cli`, `driver_errors` and `emit_c`;
  - all unit tests.
- [ ] `CC=clang cargo test -p ferro_tests` passes too.
- [ ] `cargo clippy --workspace --all-targets` reports nothing and `cargo fmt --all -- --check` is clean.
- [ ] `ferro check bad.fe --color=always` prints `\x1b[1;31merror[...]`. The default is plain on a pipe, and `--color=bogus` exits 2.
- [ ] E0301 in `println("{}", c.name)` is reported at 8:19, as in spec §4, and `tests/fail/move_locations.fe` pins the column for every operand position.
- [ ] Each hint of chapter 17's hint table is pinned by a sema unit test and a fail test.
- [ ] Driver safety:
  - `ferro build prog` (no `.fe`) and `ferro build a.fe -o a.fe` leave the source untouched;
  - an unwritable output and a missing C compiler exit 1;
  - `--cc=false` is an ICE (exit 101) that names the compiler;
  - a 5000-term sum checks.
- [ ] `ferro build x.fe --emit=c` writes `#line` directives with the absolute `.fe` path, and resets to `x.c` before the C `main`.
- [ ] `examples/` holds `fizzbuzz.fe`, `bintree.fe`, `json_tokenizer.fe`, `wordfreq.fe` (with `wordfreq.txt`) and `shapes.fe`. Each has an `// expect:` block and passes every run pass.
- [ ] `python3 bench/run.py` builds release `ferro`, records a row in `bench/results.csv`, and prints `PASS` for every example against the 50 ms budget.
- [ ] `docs/language/README.md`:
  - every v0.1 row of the status table reads Implemented;
  - its "v0.1 definition of done" section checks off each item of spec §6 and lists the three parts of the spec left undone: driver error codes, `insta` snapshots, and borrowck skipped program-wide on type errors.
