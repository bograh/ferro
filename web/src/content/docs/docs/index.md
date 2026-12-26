---
title: The Ferro language
description: "A guide to everything that works in the Ferro compiler today."
sidebar:
  label: Overview
---

Ferro is a compiled language that takes Go's readability and fast builds and combines them with Rust's guarantees: ownership without a garbage collector, enums with data, and `Result`/`Option` instead of nil.

This guide describes **what works in the compiler today**. Features that are designed but not built yet are listed under [Roadmap](#roadmap) and are marked in the text as *planned*. For the full design, see the [v0.1 design spec](../../../../../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md).

## A first program

```ferro
fn fib(n: int) -> int {
    if n < 2 { return n }
    fib(n - 1) + fib(n - 2)
}

fn main() {
    for i in 0..10 {
        print("{} ", fib(i))
    }
    println("")
}
```

```console
$ ferro run fib.fe
0 1 1 2 3 5 8 13 21 34
```

For longer programs, see the [examples](../../../../../examples/README.md): FizzBuzz, a binary search tree, a JSON tokenizer, a word counter and more.

## Chapters

1. [Lexical structure](01-lexical-structure.md): source files, comments, line breaks, literals, keywords
2. [Values and variables](02-values-and-variables.md): types, number literals, conversions, `let` and `var`, assignment, scope
3. [Expressions and operators](03-expressions-and-operators.md): arithmetic, comparison, logic, precedence, blocks
4. [Functions and control flow](04-functions-and-control-flow.md): `fn`, `if`, `while`, `for` over ranges and vectors, `loop`, `break`, `continue`, `return`
5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, format strings, `panic`, runtime checks
6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, reference conversions at calls, where references can be, matching on references, aliasing rules, `std.mem.swap` and `std.mem.replace`, drops
11. [Boxes](11-boxes.md): `Box[T]`, `*b`, `Box.into_inner`, recursive types, a binary search tree, deep `.clone()`
12. [Option and Result](12-option-and-result.md): `Option[T]`, `Result[T, E]`, `Some`/`None`/`Ok`/`Err`, type inference, the `?` operator, `unwrap` and the other methods
13. [Strings](13-strings.md): `String`, literals as values, printing, `==`, `+`, the methods, `chars`/`split_whitespace`, `parse_int`/`parse_float`, ownership, `std.mem.take`
14. [Vectors](14-vectors.md): `Vec[T]`, `vec[...]` literals, the methods, indexing and bounds checks, `for` loops over `&v` and `&mut v`, elements and ownership, the aliasing rules for elements and loops, recursive types through `Vec`
15. [Input and files](15-input-and-files.md): `read_line`, `read_file`, their errors
16. [The `ferro` tool](16-the-ferro-tool.md): `run`, `build`, `check`, and their flags
17. [Error reference](17-errors.md): every compiler error code and what it means
18. [Sharing with Rc](18-rc.md): `Rc[T]`, handles and `.clone()`, `Rc.count`, `Rc.ptr_eq`, `Rc.try_unwrap`, why shared values are read-only, shared lists. Read it after [Boxes](11-boxes.md)
19. [Generics](19-generics.md): type parameters on functions, structs, enums and `impl` blocks, type arguments, the bounds `Copy`, `Clone`, `Eq` and `Ord`

## Status

| Area | Status |
|---|---|
| Lexer: comments, newline rules, all literal forms | Implemented |
| `int` (`i64`), `bool`, `()` | Implemented |
| All integer widths, `f32`/`f64`, `char`, `as_` conversions | Implemented |
| Tuples, `{:?}` debug printing | Implemented |
| Functions, `let`/`var`, `if`/`while`/`loop` | Implemented |
| `print`/`println`/`eprintln`, `panic` | Implemented |
| Overflow and division checks | Implemented |
| Structs, methods, `impl`, `Self` | Implemented |
| Enums with data | Implemented |
| `match`, `if let`, `while let`, all pattern forms | Implemented |
| Exhaustiveness and unreachable-arm checking | Implemented |
| Diagnostics that point at the problem, hints for mechanical fixes ([chapter 17](17-errors.md)) | Implemented |
| Ownership: moves, use-after-move checks, `.clone()` | Implemented |
| References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references, conversions at calls | Implemented |
| Aliasing checks | Implemented |
| `Box[T]`, recursive types, deterministic drops | Implemented |
| `Rc[T]`: shared read-only values, `Rc.count`, `Rc.ptr_eq`, `Rc.try_unwrap` | Implemented |
| `std.mem.swap`, `std.mem.replace` | Implemented |
| `Option`, `Result`, `Some`/`None`/`Ok`/`Err`, `?`, `unwrap` and friends | Implemented |
| `String`: literals, `==`, `+`, methods, `parse_int`/`parse_float`; `std.mem.take` | Implemented |
| `Vec[T]`, `vec[...]`, indexing with bounds checks, `String.chars`/`split_whitespace` | Implemented |
| `for` loops over integer ranges, `&v` and `&mut v`; loop-variable borrows | Implemented |
| `read_line`, `read_file` | Implemented |
| Generic functions, types and `impl` blocks; the bounds `Copy`, `Clone`, `Eq` and `Ord` | Implemented |
| Debug builds that `gdb` and sanitizers map back to `.fe` lines (`#line`) | Implemented |
| The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc`, `--color` | Implemented |
| Coloured diagnostics | Implemented |
| Example programs in `examples/` | Implemented |
| Compile-speed benchmark in [`bench/`](../../../../../bench/README.md) | Implemented |
| Traits, closures, `dyn`, `Rc` | Planned (v0.2) |
| Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
| Goroutines and channels | Planned (v0.4) |
| Native backend (debug builds faster than `go build`) | Planned (v0.5) |

## v0.1 definition of done

Section 6 of the [design spec](../../../../../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md#6-v01-definition-of-done) lists what v0.1 needs before it is finished. Each item, and how it is checked:

- [x] **The example programs compile and print what they should.** [`examples/`](../../../../../examples/) holds `fizzbuzz.fe`, `bintree.fe` (`Box`, recursion, enums), `json_tokenizer.fe` (enums, `match`, `Result`, `?`), `wordfreq.fe` (a `Vec` of `(String, int)` with linear search, `read_file`) and `shapes.fe`. The test harness (`cargo test -p ferro_tests`) builds and runs each one and compares its output with the `// expect:` block at the end of the file.
- [x] **Each ownership rule, and E0401, has a fail test.** The harness checks that every file in `tests/fail/` produces exactly the errors its `// error:` comments list. Among them:

  | Code | Fail tests |
  |---|---|
  | E0301 | `move_errors.fe`, `move_exits.fe`, `box_moves.fe`, `for_use_after_move.fe` |
  | E0302 | `method_errors.fe`, `reference_errors.fe`, `mut_behind_shared_ref.fe` |
  | E0303 | `alias_errors.fe`, `alias_non_place.fe`, `compound_assign_alias.fe` |
  | E0304 | `alias_errors.fe`, `for_borrows.fe`, `option_moves.fe` |
  | E0305 | `move_out_errors.fe`, `option_moves.fe` |
  | E0306 | `move_out_errors.fe`, `box_errors.fe`, `vec_moves.fe` |
  | E0310 | `reference_errors.fe`, `box_errors.fe`, `vec_errors.fe` |
  | E0401 | `exhaustiveness.fe`, `option_exhaustiveness.fe` |

- [x] **Every run test passes, and stays clean under ASan and UBSan.** The harness builds and runs every program in `tests/run/` and `examples/` in three passes: a plain debug build, a debug build with `tcc` (skipped when `tcc` isn't installed), and a build with `-fsanitize=address,undefined`, where any sanitizer report fails the test.
- [x] **`ferro check` takes under 50 ms on each example.** `python3 bench/run.py` times `ferro check` on every `examples/*.fe` and prints `PASS` or `FAIL` against the budget. See [`bench/`](../../../../../bench/README.md).
- [x] **`ferro run examples/*.fe` works on Linux x86-64 with `cc`.** With `CC` unset, the sanitized pass builds with `cc`, and so does the plain pass when `tcc` isn't installed. `CC=clang cargo test -p ferro_tests` reruns the plain and sanitized passes with clang. `ferro run` builds a program the same way and then runs it.

Three parts of the spec are not done in v0.1, by choice:

- **Driver errors have no code.** Errors about the command line or an unreadable file (`error: cannot read ...`) are not diagnostics about a program, so they have no `E` code.
- **No `insta` snapshot tests.** The spec's section 5 suggests snapshot tests for the lexer and parser. Ferro uses no third-party crates, so those stages have ordinary unit tests that compare against expected values written out in the test.
- **One type error skips all borrow checking.** The spec skips borrow checking only for functions that failed to type-check. Ferro skips it for the whole program when any function has a type error, so ownership errors show up after the type errors are fixed.

## Roadmap

Next is the rest of v0.2, described in the [v0.2 design spec](../../../../../docs/superpowers/specs/2026-12-24-ferro-v0.2-design.md): traits, closures and `dyn`. Generics and `Rc`, its first parts, work today. For the versions after that, see §7 of the [v0.1 design spec](../../../../../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md#7-roadmap-beyond-this-spec).
