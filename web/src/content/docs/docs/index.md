---
title: The Ferro language
description: "A guide to everything that works in the Ferro compiler today."
sidebar:
  label: Overview
---

Ferro is a compiled language that takes Go's readability, fast builds and goroutines and combines them with Rust's guarantees: ownership without a garbage collector, enums with data, `Result`/`Option` instead of nil, and no data races.

This guide describes **what works in the compiler today**. Features that are designed but not built yet are listed under [Roadmap](#roadmap) and are marked in the text as *planned*. For the full design, see the design specs of [v0.1](../../../../../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md), [v0.2](../../../../../docs/superpowers/specs/2026-12-24-ferro-v0.2-design.md), [v0.3](../../../../../docs/superpowers/specs/2026-12-27-ferro-v0.3-design.md) and [v0.4](../../../../../docs/superpowers/specs/2026-12-31-ferro-v0.4-design.md).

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

For longer programs, see the [examples](../../../../../examples/README.md): FizzBuzz, a binary search tree, a JSON tokenizer, a hash map, a word counter in two packages that counts on every core, a prime sieve made of goroutines, a worker pool and more.

## Chapters

1. [Lexical structure](01-lexical-structure.md): source files, comments, line breaks, literals, keywords
2. [Values and variables](02-values-and-variables.md): types, number literals, conversions, `let` and `var`, assignment, scope
3. [Expressions and operators](03-expressions-and-operators.md): arithmetic, comparison, logic, precedence, blocks
4. [Functions and control flow](04-functions-and-control-flow.md): `fn`, `if`, `while`, `for` over ranges, vectors and channels, `loop`, `break`, `continue`, `return`, functions that never return (`-> !`), `std.process.exit` and `args`
5. [Printing, panics and overflow](05-printing-panics-and-overflow.md): `print`, `println`, `format`, format strings, `panic`, `assert`, `assert_eq`, runtime checks
6. [Tuples](06-tuples.md): tuple values and types, `.0` access, destructuring with `let`
7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, `var` in patterns, exhaustiveness
10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, reference conversions at calls, where references can be, matching on references, aliasing rules, `std.mem.swap` and `std.mem.replace`, drops
11. [Boxes](11-boxes.md): `Box[T]`, `*b`, `Box.into_inner`, recursive types, a binary search tree, deep `.clone()`
12. [Option and Result](12-option-and-result.md): `Option[T]`, `Result[T, E]`, `Some`/`None`/`Ok`/`Err`, type inference, the `?` operator, `unwrap`, `map` and the other methods
13. [Strings](13-strings.md): `String`, literals as values, printing, `==`, `+`, the methods, `chars`/`split_whitespace`, byte positions with `substring` and `find`, `parse_int`/`parse_float`, ownership, `std.mem.take`
14. [Vectors](14-vectors.md): `Vec[T]`, `vec[...]` literals, the methods, indexing and bounds checks, `for` loops over `v`, `&v` and `&mut v`, elements and ownership, the aliasing rules for elements and loops, recursive types through `Vec`
15. [Input and files](15-input-and-files.md): `read_line`, `read_file`, their errors
16. [The `ferro` tool](16-the-ferro-tool.md): `run`, `build`, `check`, `test`, `fmt`, programs of several files, the options, and arguments for the program
17. [Error reference](17-errors.md): every compiler error code and what it means
18. [Sharing with Rc](18-rc.md): `Rc[T]`, handles and `.clone()`, `Rc.count`, `Rc.ptr_eq`, `Rc.try_unwrap`, why shared values are read-only, shared lists. Read it after [Boxes](11-boxes.md)
19. [Generics](19-generics.md): type parameters on functions, structs, enums and `impl` blocks, type arguments, the bounds `Copy`, `Clone`, `Eq`, `Ord` and `Hash`
20. [Traits](20-traits.md): declaring and implementing traits, traits as bounds, default methods, `Self`, how a method is found, which impls are allowed, printing your own types with `{}`
21. [Functions as values and closures](21-closures.md): function types, `fn(x) => ...`, parameters that are patterns, what a closure captures, `mut fn`, borrowed functions, functions in fields, the methods that take functions
22. [Formatting](22-formatting.md): `ferro fmt`, the Ferro style, what it never changes, which files it finds
23. [Packages](23-packages.md): `ferro.mod`, `import`, `pub`, what is private, impls across packages, `ferro check --all`
24. [Testing](24-testing.md): test files, `test_` functions, `ferro test`, what it prints
25. [Goroutines and tasks](25-goroutines.md): `go`, `Task[T]` and `join`, what a goroutine may be given, sharing through `Rc`, `std.time`, panics, `FERRO_THREADS`
26. [Channels](26-channels.md): `chan[T](capacity)`, `Sender[T]` and `Receiver[T]`, `send` and `recv`, closing by dropping the senders, `for` loops over a receiver, what is left in a channel, the deadlock report, `select` and timeouts
27. [Sharing with Mutex](27-mutex.md): `Mutex[T]`, `lock` with a function, waiting, locking twice, deadlocks, what runs while a mutex is held

## Status

| Area | Status |
|---|---|
| Lexer: comments, newline rules, all literal forms | Implemented |
| `int` (`i64`), `bool`, `()` | Implemented |
| All integer widths, `f32`/`f64`, `char`, `as_` conversions | Implemented |
| Tuples, `{:?}` debug printing | Implemented |
| Functions, `let`/`var`, `if`/`while`/`loop` | Implemented |
| Functions that never return (`-> !`); `std.process.exit` and `std.process.args`, passed on by `ferro run` | Implemented |
| `print`/`println`/`eprintln`, `format`, `panic`, `assert`, `assert_eq` | Implemented |
| Overflow and division checks | Implemented |
| Structs, methods, `impl`, `Self` | Implemented |
| Enums with data | Implemented |
| `match`, `if let`, `while let`, all pattern forms; `var` inside a pattern | Implemented |
| Exhaustiveness and unreachable-arm checking | Implemented |
| Diagnostics that point at the problem, hints for mechanical fixes ([chapter 17](17-errors.md)) | Implemented |
| Ownership: moves, use-after-move checks, `.clone()` | Implemented |
| References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references, conversions at calls | Implemented |
| Aliasing checks | Implemented |
| `Box[T]`, recursive types, deterministic drops | Implemented |
| `Rc[T]`: shared read-only values, `Rc.count`, `Rc.ptr_eq`, `Rc.try_unwrap` | Implemented |
| `std.mem.swap`, `std.mem.replace`, `std.mem.drop` | Implemented |
| `Option`, `Result`, `Some`/`None`/`Ok`/`Err`, `?`, `unwrap` and friends | Implemented |
| `String`: literals, `==`, `+`, methods, `parse_int`/`parse_float`; `std.mem.take` | Implemented |
| `String` byte positions: `substring`, `find`, `find_from`, `find_whitespace_from`, `is_char_boundary` | Implemented |
| `Vec[T]`, `vec[...]`, indexing with bounds checks, `String.chars`/`split_whitespace` | Implemented |
| `for` loops over integer ranges `a..b` and `a..=b`, `&v` and `&mut v`, and a vector `v` they consume; loop-variable borrows | Implemented |
| `read_line`, `read_file` | Implemented |
| Generic functions, types and `impl` blocks; the bounds `Copy`, `Clone`, `Eq`, `Ord` and `Hash` | Implemented |
| Traits: `impl Trait for Type`, default methods, associated functions, traits as bounds | Implemented |
| The built-in traits `Eq`, `Ord`, `Hash`, `Clone`, `Drop` and `Display` for your own types; `format` | Implemented |
| Functions as values, closures, closure parameters that are patterns, `fn` and `mut fn` types; `map`, `and_then`, `unwrap_or_else`, `map_err`, `filter`, `retain`, `sort_by` | Implemented |
| `dyn Trait`: `Box[dyn Shape]`, `Rc[dyn Shape]`, `&dyn Shape` | Implemented |
| Debug builds that `gdb` and sanitizers map back to `.fe` lines (`#line`) | Implemented |
| Programs of several files: all `.fe` files in a directory | Implemented |
| Packages: `ferro.mod`, `import`, `pub`, `ferro check --all` | Implemented |
| Tests: `_test.fe` files, `ferro test`, `--filter`, `--jobs` | Implemented |
| The `ferro` tool: `run`, `build`, `check`, `--release`, `--emit=c`, `--timings`, `--cc`, `--color`, `--help`, `--version` | Implemented |
| Coloured diagnostics | Implemented |
| `ferro fmt`: one style, which never changes what a program means | Implemented |
| Example programs in `examples/` | Implemented |
| Compile-speed benchmark in [`bench/`](../../../../../bench/README.md) | Implemented |
| Goroutines: `go`, `Task[T]` and `join`, stacks that are checked, panics in goroutines, `FERRO_THREADS` | Implemented |
| Channels: `chan[T](capacity)`, `Sender[T]`, `Receiver[T]`, closing by dropping, `for v in rx` and `for v in &rx`, the deadlock report | Implemented |
| `select`, with `default` and timeouts; `std.time`: `sleep_ms`, `after_ms`, `now_ms` | Implemented |
| `Mutex[T]`, and `Rc` shared between goroutines | Implemented |
| Programs without goroutines start no threads and compile no scheduler | Implemented |
| Native backend (debug builds faster than `go build`) | Planned (v0.5) |

## What a release is checked against

Each version has a list of things that must hold before it is finished: section 6 of the [v0.1 design spec](../../../../../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md#6-v01-definition-of-done), section 9 of the [v0.2 design spec](../../../../../docs/superpowers/specs/2026-12-24-ferro-v0.2-design.md#9-definition-of-done), section 8 of the [v0.3 design spec](../../../../../docs/superpowers/specs/2026-12-27-ferro-v0.3-design.md#8-definition-of-done) section 9 of the [v0.4 design spec](../../../../../docs/superpowers/specs/2026-12-31-ferro-v0.4-design.md#9-definition-of-done) and section 3 of the [v0.4.1 spec](../../../../../docs/superpowers/specs/2026-12-31-ferro-v0.4.1-gaps.md#3-definition-of-done). In short:

- **The example programs print what they should.** `cargo test -p ferro_tests` builds and runs every program in [`examples/`](../../../../../examples/) and `tests/run/`, and compares its output with the `// expect:` block in it. v0.4's finish line is [`wordcount`](../../../../../examples/wordcount/), a program of two packages with tests that counts words on every core; since v0.4.1 it is at least twice as fast as v0.3's on four cores.
- **Every program that worked still works.** The tests of v0.3 run with the same code and print the same. A program that never says `go` compiles to the same C as before.
- **Every rule has a test that breaks it.** Each file in `tests/fail/` must produce exactly the errors that its `// error:` comments list.
- **No memory errors.** Every run test also runs under AddressSanitizer and UndefinedBehaviorSanitizer, with gcc and with clang. Any report fails the test.
- **No data races.** The goroutine tests and examples also run under ThreadSanitizer, built with clang.
- **`ferro check` stays fast.** It takes under 50 ms on each example. `python3 bench/run.py` measures it; see [`bench/`](../../../../../bench/README.md).

Two things to know about the compiler as it is:

- **Errors about the command line or an unreadable file have no code.** They aren't about a program.
- **One type error hides all ownership errors.** Ownership is checked once the whole program has the right types, so those errors show up after the type errors are fixed.

## Roadmap

v0.4 is done: [goroutines](25-goroutines.md), [channels and `select`](26-channels.md) and [`Mutex`](27-mutex.md), as described in the [v0.4 design spec](../../../../../docs/superpowers/specs/2026-12-31-ferro-v0.4-design.md). v0.4.1 closes the gaps that programs kept running into, as the [v0.4.1 spec](../../../../../docs/superpowers/specs/2026-12-31-ferro-v0.4.1-gaps.md) lists: [functions that never return](04-functions-and-control-flow.md#functions-that-never-return), [`std.process`](04-functions-and-control-flow.md#ending-the-program) and [arguments from `ferro run`](16-the-ferro-tool.md#arguments-for-the-program), and [string byte positions](13-strings.md#byte-positions), with which the parallel word count reaches twice v0.3's speed. Next is v0.5, with a native backend that doesn't need a C compiler. For the versions after that, see §7 of the [v0.1 design spec](../../../../../docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md#7-roadmap-beyond-this-spec).
