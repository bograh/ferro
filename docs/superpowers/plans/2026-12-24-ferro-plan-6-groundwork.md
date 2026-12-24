# Ferro Plan 6: Groundwork for v0.2

**Goal:** Prepare the compiler for generics, traits and closures without adding any of them. After this plan, forgetting to handle a new kind of call is a compile error in the compiler, not a missing safety check in Ferro.

**Spec:** [v0.2 design](../specs/2026-12-24-ferro-v0.2-design.md), section 10, step 1.

## Constraints

- **No behaviour change**, except task 4. Every program in the repository must give the same diagnostics, exit status and generated C as v0.1.0. Task 3 may only reorder the C.
- The rules of plans 1 to 5 still hold: no third-party crates, clippy and fmt clean at every commit, ISO C11 output, clean under ASan and UBSan, builds with Rust 1.88.
- No new error codes.

## Tasks

Tasks 1, 2 and 3 touch different crates and run in parallel.

### 1. Calls in the ownership checks (`ferro_sema`, `ferro_fir/src/lower.rs`)

Part of [#24](https://github.com/bograh/ferro/issues/24).

- [x] Replace the catch-all cases on `MethodRes`, `Res` and `Builtin` in `own.rs` and `own/alias.rs` with exhaustive matches. A new variant must not compile until each check says what it does.
- [x] Decide what a call's callee is in one place: a variant constructor, a function, a builtin, a call that was already reported, or any other expression. The type checker, both ownership checks and lowering all use that answer. An "other expression" callee is visited like an operand, so closures only have to fill that case in.
- [x] Move method calls (`method_call`, `box_call`, `std_call`, `mem_call`, `assoc_call` and their helpers) from `expr.rs` into a new `method.rs`. Code moves only, in a commit of its own.

### 2. Faster borrow checking (`ferro_borrowck`)

The first part of [#8](https://github.com/bograh/ferro/issues/8).

- [x] `InitAnalysis::compute` takes blocks in reverse postorder and doesn't search its worklist.
- [x] A test that counts block visits, not time, on a function with many `if`s.
- [x] Which move an E0301 names must stay the same for every existing test.

### 3. Order of the generated C (`ferro_codegen_c`)

- [x] Write types first, then prototypes of all functions, then generated helpers, then the program's functions. Generated helpers will call `clone`, `eq` and `drop` methods in v0.2.
- [x] A test that pins the order.

### 4. `Self` is not a variable ([#10](https://github.com/bograh/ferro/issues/10))

- [x] A bare `Self` pattern is E0101, in `match`, `let` and `for`, with a hint to write `Self.Variant` or `Self { .. }`.
- [x] A fail test and a line in the error reference.

## Done when

- [x] All tests pass with gcc and clang, and in CI with tcc.
- [x] The comparison with v0.1.0 finds no difference except those of tasks 3 and 4.
- [x] `ferro check` on the 500-variable program of #8 takes well under a second.
- [x] The 50,000-line benchmark is no slower than v0.1.0.

## Results

- The 500-variable program of #8 checks in 0.15 s, down from about 19 s. The 50,000-line benchmark takes 341 ms against 355 ms for v0.1.0 (median of 15 runs each, whole process).
- **One change in messages:** when several moves of a variable reach a use, E0301 now names the first one in the source. v0.1.0 named the one its search happened to reach first. No program is accepted or rejected differently because of it.
- An independent review compared about 111,000 generated programs with v0.1.0 and found no other difference. It found three places where a new case could still be forgotten. Two are fixed here; the third, the catch-all cases in `contains_ref` and `needs_drop`, is fixed in plan 7, which rewrites them.
- Two crashes that v0.1.0 also had are fixed: `let () = t` on a tuple, and `A => ..` for a variant with several fields. `()` now works as a pattern, so `Ok(()) => ..` compiles.

## For the closures plan

- `CallRes::Expr` stands for a call to a value. Until closures exist, such calls are always rejected (E0214), and the callee isn't type-checked. Closures must give it `ArgUse::Params` and check its callee. Once callees have a type, `AliasCheck::call` and `escapes_in` check such calls without further changes.
