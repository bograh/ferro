# Ferro Plan 3: Ownership, Borrowing, Box and Drops Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Ferro values owned. References become values (`&T`/`&mut T` parameters, `&`, `*`). Non-Copy values move, and a use after a move is rejected by a flow-sensitive check. Borrows within one call or one match arm can't alias. `Box[T]` allows recursive types. Every owned value is dropped deterministically at the end of its scope, with drop flags where a move happens on only some paths.

**Architecture:** The rules split into two passes. The *lexical* rules (E0302–E0307, E0310: where references may go, what may be moved at all, aliasing within a call or an arm) are checked in sema over the AST and its types, in the new `ferro_sema/src/own.rs` and `own/alias.rs`. The *flow-sensitive* work runs on FIR in the new crate `ferro_borrowck`: an initialization dataflow (`InitAnalysis`) drives both the use-after-move check (E0301) and drop elaboration. FIR gains `Operand::Move`, `StatementKind::Consume` (a pattern used up the scrutinee), `Rvalue::Clone`, `Rvalue::BoxNew`/`BoxInner` and `StatementKind::Drop { place, flag }`. Lowering emits a `Drop` for every needs-drop local at every exit from its scope; elaboration removes the drops of values that can't be there, keeps the certain ones, and guards the rest with a `bool` flag local. C codegen gives each needs-drop type a `ferro_drop_<ty>` and each type a `ferro_clone_<ty>` (deep for boxes); a `Box[T]` is a `T *` from `ferro_alloc`. The pipeline is: parse → sema (types, then `own.rs`) → lower → borrowck (E0301) → drop elaboration → validate (debug builds) → C.

**Tech Stack:** Rust 2024 edition, no third-party crates, C11 (`cc`; `tcc` for debug builds when it is on `PATH`), linked with `-lm`.

**Where this fits:** Plan 3 of the five plans for the v0.1 spec (`docs/superpowers/specs/2026-12-08-ferro-v0.1-design.md`). It covers spec §2.6 (ownership and borrowing), plus `Box[T]`, `.clone()` and `std.mem.swap`/`std.mem.replace`. Plan 4 adds `String`, `Vec`, `Option`, `Result`, `?`, `for` loops (with their loop-variable borrows), `std.mem.take` and indexing `v[i]` (with the rule that `v[i]` overlaps all of `v`).

## Global Constraints

- Everything in Plans 1 and 2's Global Constraints still holds: the crate layout, `.fe` files, the CLI, error code ranges, panic format and exit code 101, overflow semantics, no third-party crates, clippy and fmt clean at every commit, generated C that compiles with `-std=c11` and runs cleanly under `-fsanitize=address,undefined`, `W` codes for warnings, `{:?}` matching Rust's `Debug`, and documentation landing with each feature.
- Ownership errors use E03xx: E0301 (use of a moved value), E0302 (mutation needs a mutable place), E0303 (conflicting borrows in one call), E0304 (a place borrowed by a match binding), E0305 (moving out of a reference), E0306 (moving out of a field or a box), E0307 (a guard moves a binding), E0310 (a reference where references can't go). Wrong type arguments (`Box`, `Box[int, int]`, `int[bool]`) are E0236.
- E0301 comes from `ferro_borrowck`, which runs only when sema reported no errors. A fail test that expects E0301 can't also expect a sema error, so those go in separate files.
- **Copy vs move:** scalars, `()`, `!`, references (`&T` *and* `&mut T`) and tuples made only of Copy types are copied. Everything else moves: structs, enums (even all-scalar ones), other tuples, and `Box`. Passing an `&mut` place on is an implicit reborrow; E0303 polices aliasing.
- **Moves are of whole locals only.** `Operand::Move(place)` and `StatementKind::Consume(place)` always have `place.proj.is_empty()`; the FIR validator checks this. Every other move is rejected by sema (E0305, E0306). Drop flags are therefore per whole local.
- **References never escape.** A reference type may only be the whole type of a parameter, and `&`/`&mut` may only be a call argument or a `match`/`if let`/`while let` scrutinee (E0310). So no lifetimes are needed.
- **The sanitized pass is the leak and double-free oracle.** Every run test runs under ASan, UBSan and LeakSanitizer (`run_tests_sanitized`); a leak, a double free or a use after free fails it. Drop code has no other runtime test.
- **Panics end with `_Exit(101)`** after flushing, without dropping anything. `atexit` handlers (and so LeakSanitizer's report) don't run, so the values a panic abandons aren't reported as leaks. `ferro_alloc` panics with "out of memory".
- **Docs:** ownership is chapter 10 (`10-ownership.md`) and boxes chapter 11 (`11-boxes.md`); the tool and errors chapters move to 12 and 13 (`13-errors.md` lists every code).
- Each task ends with all tests green: `cargo test --workspace` (run, sanitized, tcc if installed, and fail tests), `CC=clang cargo test -p ferro_tests`, `cargo clippy --workspace --all-targets` with no warnings, and `cargo fmt --all -- --check`.

## Deviations from the spec

Each of these is deliberate.

- **Lexical ownership checks live in sema, not borrowck.** The spec's architecture table puts all of §2.6 in `ferro_borrowck`. Here, E0302–E0307 and E0310 are checked in `ferro_sema/src/own.rs` (and `own/alias.rs`), because they need no dataflow and the AST gives exact spans. `ferro_borrowck` does only E0301 and drop elaboration.
- **A moving arm consumes the whole scrutinee; there are no partial moves.** An arm (or `let`, `if let`, `while let`) whose pattern binds a non-Copy value by value uses up the whole scrutinee (`Consume`), and the parts no binding took (`_`, `..`, unbound fields) are dropped at once. Non-moving arms leave the scrutinee untouched, and the check is flow-sensitive, so after `match opt { Some(x) => use(x), None => {} }` the value is moved only on the `Some` path. A moving pattern on a field (`match p.inner`) or on `*b` is E0306; on `*r` it is E0305.
- **Borrow timing in E0303.** The spec says the borrowed arguments of one call follow "one `&mut` or many `&`". A borrow made inside a nested call ends when that call returns (no call returns a reference), and an access made before another argument's borrow starts conflicts with it only if it is a move. So `f(g(&mut a), &a)` and `f(p.x, &mut p)` are accepted, while `f(&mut a, g(&a))` and `f(&mut p, p.x)` are E0303, as in Rust.
- **Two-phase `&mut self` receivers.** An auto-ref'd `&mut self` receiver is only reserved while the arguments are evaluated, so `p.set_x(p.x + 1)` is fine. `a.m(&a)`, `a.eat(a)` and an explicit `mr(&mut p, p.sum())` are still E0303.
- **E0301 spans are at statement and call granularity.** Call arguments carry no spans of their own, so a move into an argument is reported on the whole call. A use of a moved scrutinee is reported on the first pattern test, i.e. the first arm's line, not the `match` keyword. E0301 is reported once per variable per function.
- **E0304 is coarse.** The whole scrutinee path is borrowed for the arm, not only the bound sub-path. Plain Copy reads of it are allowed even under `&mut` bindings; `print` arguments count as `&` borrows.
- **`&` may borrow a temporary** (`&5`, `&(a * 2)`, `&make()`), although the spec says `&place`. E0302 applies only to places. A reference to a reference (`&&T`, `&&x`) is E0310; multi-level references still arise from matching on `&r`, and auto-deref looks through any depth.
- **Reference conversions at call arguments**, which the spec doesn't mention: `&mut T` → `&T`, and through any number of boxes `&Box[T]` → `&T` and `&mut Box[T]` → `&mut T` or `&T`, as Rust's deref coercion. Only at call arguments; elsewhere write `&*b`.
- **Patterns don't look into boxes.** A box is matched only by `_` or a binding (Rust has no stable box patterns); write `match *b` or `match &*b`. `.clone()` on a box clones the box with its contents; on a reference it clones the referent.
- **`print` arguments never move**: they are read in place, and E0303 treats them as `&` borrows.
- **`std` is not a module.** `std.mem.swap` and `std.mem.replace` are recognized paths when `std` isn't a local; `std` alone is E0201 and an unknown `std.mem.f` is E0225. `std.mem.take` is Plan 4.

## How to read the code in this plan

Each task shows **new files in full** and **changes to existing files as unified diffs** against the state the previous task left. The diffs are complete: every line to add or remove is shown, including the unit tests that live inside source files. To apply a diff block, save it and run `git apply --3way <file>`, or edit by hand using the context lines. Run `cargo fmt` after applying.

## File Structure

```
Cargo.toml, Cargo.lock    workspace gains ferro_borrowck
crates/
  ferro_syntax/src/   ast.rs     TypeExprKind::{Ref, Generic}, ExprKind::{Ref, Deref}
                      parser.rs  `&T`/`&mut T`/`&&` types, prefix `&`/`&mut`/`*`, `Name[T, ...]`
                      dump.rs
  ferro_sema/src/     ty.rs      TyKind::Box; is_copy, needs_drop, auto_deref, deref_mutability, strip_refs
                      tables.rs  MethodRes::{Clone, BoxNew, BoxInner, MemSwap, MemReplace}, Coercion, moving_binding
                      check.rs   type positions (E0310), Box type args (E0236), runs the own.rs passes
                      expr.rs    `&`, `*`, mutable borrows (E0302), .clone(), Box.new/into_inner,
                                 call-argument conversions, std.mem
                      own.rs     where references go (E0310), moves (E0305-E0307)
                      own/alias.rs  aliasing: paths, E0303, E0304
                      pat.rs  exhaust.rs  lib.rs  (small changes for references and boxes)
  ferro_fir/src/      fir.rs     Operand::Move, Consume, Clone, BoxNew/BoxInner, Drop, Callee::{MemSwap, MemReplace}
                      lower.rs   moves, scope stack and drops, coercion reborrows
                      lower/pat.rs  pattern consumption and residue drops
                      pretty.rs  validate.rs
  ferro_borrowck/     (new) init.rs   initialization dataflow (InitAnalysis)
                            check.rs  use of a moved value (E0301)
                            drops.rs  drop elaboration and drop flags
  ferro_codegen_c/src/ lib.rs  types.rs  (drop and clone glue, Box as T *, forward typedefs)
  ferro_runtime/c/    ferro_rt.h/.c  ferro_alloc, ferro_free, panics via _Exit(101)
  ferro_driver/       Cargo.toml  src/lib.rs (borrowck and drops stages; Frontend.fir)
docs/language/        10-ownership.md, 11-boxes.md (new); 12-the-ferro-tool.md, 13-errors.md (renamed);
                      README.md and chapters 01-09 touched where they pointed forward
tests/run, tests/fail new programs per task; existing programs that reuse moved values get .clone()
```

---

### Task 1: References as values: `&T`/`&mut T` parameters, `&` and `*`, auto-deref, E0310, E0302

In Plan 2, references exist only as method receivers. This task makes them values that can be passed to functions (spec §2.6.2–3). Nothing moves yet; that is Task 2.

- **Syntax:** types `&T` and `&mut T`; prefix `&e`, `&mut e` and `*e`, at the precedence of `-` and `!`. `&&` is one lexer token and is split into two levels. `mut` after `&` is eaten by the parser, so it stays an ordinary identifier elsewhere.
- **Where references may go (E0310):** a reference type only as the *whole* type of a parameter; anywhere else (return type, field, `let` annotation, inside a tuple, a reference to a reference) is E0310 and the type becomes the error type so it isn't reported again. A `&`/`&mut` expression only as a call argument (functions, methods, associated functions, `print`) or the scrutinee of `match`/`if let`/`while let`. A `let`/`var` whose type contains a reference, and a tuple with a reference element, are E0310. Pattern bindings through a reference are fine.
- **Mutation (E0302):** `&mut place` needs a place reached through a `var` or through `&mut` only. Assigning through `&` (`*r = 1`, `r.x = 1`) is now E0302 (it was E0208); plain `x = 1` on a `let` is still E0208. `&mut self` receivers and `&mut` expressions share `check_mut_borrow`: receivers reborrow through references, `&mut r` borrows the local `r`.
- **Borrowing temporaries:** `&5`, `&(a * 2)`, `&mut f()` borrow a temporary. The expected pointee type flows into the operand, so `f(&200)` works for an `&u8` parameter.
- **Auto-deref** looks through any number of references for fields and methods. A place behind references is mutable only if every level is `&mut`.
- **`*r`** is a place: it reads the pointee, and `*r = v` / `*r += v` assign through `&mut`. `*` on a non-reference is E0219.
- **Printing** a reference prints the pointee. **Codegen** needed no changes: references were already `T *`.
- **Docs:** chapter 10 (ownership) starts here; the tool and errors chapters are renumbered to 12 and 13.

**Files:**
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Create: `crates/ferro_sema/src/own.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `docs/language/01-lexical-structure.md`
- Modify: `docs/language/03-expressions-and-operators.md`
- Modify: `docs/language/07-structs-and-methods.md`
- Modify: `docs/language/09-pattern-matching.md`
- Create: `docs/language/10-ownership.md`
- Rename: `docs/language/10-the-ferro-tool.md` → `docs/language/12-the-ferro-tool.md`
- Rename: `docs/language/11-errors.md` → `docs/language/13-errors.md`
- Modify: `docs/language/README.md`
- Modify: `tests/fail/method_errors.fe`
- Test: `tests/fail/reference_errors.fe`
- Test: `tests/run/references.fe`

**Interfaces:**
- Consumes: Plan 2's `TyKind::Ref`, `TyCtx::{pointee, auto_deref}`, `Proj::Deref`, `Rvalue::Ref`, `PlaceMut`, `place_mutability` and the method receiver machinery.
- Produces:
  - AST: `TypeExprKind::Ref(bool /*mutable*/, Box<TypeExpr>)`, `ExprKind::{Ref(bool, ExprId), Deref(ExprId)}`. Parser: `parse_ref`, `eat_mut`.
  - `TyCtx::{auto_deref(Ty) -> Ty /* every level */, deref_mutability(Ty) -> Option<bool>, contains_ref(Ty) -> bool}`; `is_copy` is true for `Ref`.
  - Sema `own.rs` (new, `mod own` in `lib.rs`): `TypePos::{Param, Return, Field, Let}`, `Checker::{resolve_type_at(&TypeExpr, TypePos) -> Ty, check_ref_escapes(&Block)}`; `check_fn` calls `check_ref_escapes` after type checking.
  - Sema `expr.rs`: `Checker::{ref_expr(mutable, ExprId, Option<Ty>) -> Ty, deref_expr(ExprId, ExprId) -> Ty, check_mut_borrow(ExprId, is_receiver: bool), is_place_form(ExprId) -> bool, place_root(ExprId) -> Option<LocalId>, behind_ref_hint(ExprId) -> String}` (`check_mut_borrow` replaces `check_mut_receiver`).
  - Lowering: `ExprKind::Deref` is a place expression (`place_of(base).project(Proj::Deref)`); `ExprKind::Ref` lowers to `Rvalue::Ref`; `deref_place_of` peels every reference; `receiver()` passes a receiver on when its type equals the parameter type and otherwise borrows the fully dereferenced place.
  - Error codes: E0310; E0302 extended (assignment through `&`); E0219 for `*` on a non-reference.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below. `method_errors.fe` changes one annotation: assigning to `self.x` in a `&self` method is now E0302 instead of E0208. The sema unit test `methods`, which expected E0208 for the same program, is updated in Step 3, alongside the new parser test `references`, the sema tests `references`, `references_must_not_escape` and `mutation_through_references`, the FIR pretty test `references_and_auto_deref` and the validator test `checks_references`.

Modify `tests/fail/method_errors.fe`:

```diff
diff --git a/tests/fail/method_errors.fe b/tests/fail/method_errors.fe
index 0e58562..f5964fe 100644
--- a/tests/fail/method_errors.fe
+++ b/tests/fail/method_errors.fe
@@ -7,7 +7,7 @@ impl P {
     fn read(&self) -> int { self.x }
     fn poke(&mut self) { self.x += 1 }
     fn bad(&self) {
-        self.x = 2 // error: E0208 @ 10
+        self.x = 2 // error: E0302 @ 10
         self.poke() // error: E0302 @ 11
     }
 }
```

Create `tests/fail/reference_errors.fe`:

```ferro
type Point struct {
    x: int
    y: int
}

type Line struct {
    a: Point
    b: Point
}

impl Point {
    fn sum(&self) -> int { self.x + self.y }
    fn shift(&mut self) { self.x += 1 }
}

// E0310: reference types anywhere but the whole type of a parameter.
type Holder struct {
    p: &Point // error: E0310 @ 18
}

type Slot enum {
    Full(r: &mut int) // error: E0310 @ 22
    Empty
}

fn first(l: &Line) -> &Point { // error: E0310 @ 26
    panic("no")
}

fn pair(t: (int, &int)) {} // error: E0310 @ 30

fn double(r: &&int) {} // error: E0310 @ 32

fn take(r: &int) {}

fn take_mut(r: &mut int) {}

// E0310: references that would escape.
fn escapes(p: &Point, l: &Line) {
    var x = 1
    let pt = Point { x: 1, y: 2 }
    let a = &x // error: E0310 @ 42
    let b: &int = p // error: E0310 @ 43
    let c = p // error: E0310 @ 44
    var d = p // error: E0310 @ 45
    let Line { a: e, .. } = l // error: E0310 @ 46
    let _ = (1, &x) // error: E0310 @ 47
    let _ = (p, 1) // error: E0310 @ 48
    let _ = (&pt).sum() // error: E0310 @ 49
    let _ = { &x } // error: E0310 @ 50
    match &&x { // error: E0310 @ 51
        _ => {}
    }
    // Allowed: call arguments, scrutinees, and match bindings.
    take(&x)
    match l {
        Line { a: q, .. } => take(&q.x)
    }
}

// E0302: mutation needs a mutable place.
fn mutation(r: &int, m: &mut int, p: &Point, s: &Line) {
    let (x, q) = (1, Point { x: 0, y: 0 })
    take_mut(&mut x) // error: E0302 @ 64
    *r = 1 // error: E0302 @ 65
    *r += 1 // error: E0302 @ 66
    p.x = 2 // error: E0302 @ 67
    take_mut(&mut *r) // error: E0302 @ 68
    take_mut(&mut p.y) // error: E0302 @ 69
    p.shift() // error: E0302 @ 70
    s.a.shift() // error: E0302 @ 71
    take_mut(&mut q.x) // error: E0302 @ 72
    match s {
        Line { a, .. } => a.x = 3 // error: E0302 @ 74
    }
    let _ = *x // error: E0219 @ 76
    // Allowed: through `&mut`, and on `var`s.
    *m = 5
    take_mut(m)
    var y = 2
    take_mut(&mut y)
}

fn main() {}
```

Create `tests/run/references.fe`:

```ferro
type Point struct {
    x: int
    y: int
}

type Line struct {
    a: Point
    b: Point
}

type Shape enum {
    Circle(center: Point, r: f64)
    Seg(line: Line)
    Empty
}

impl Point {
    fn sum(&self) -> int {
        self.x + self.y
    }

    fn shift(&mut self, d: int) {
        self.x += d
        self.y += d
    }
}

fn swap(a: &mut int, b: &mut int) {
    let t = *a
    *a = *b
    *b = t
}

fn bump(n: &mut int) {
    *n += 1
}

// Passes its `&mut` parameter on to another function.
fn bump_twice(n: &mut int) {
    bump(n)
    bump(n)
}

fn move_point(p: &mut Point, dx: int, dy: int) {
    p.x += dx
    p.y = p.y + dy
}

// Auto-deref through a reference to a struct holding a struct.
fn stretch(l: &mut Line) {
    l.b.x *= 2
    move_point(&mut l.a, -1, -1)
    l.b.shift(10)
}

fn line_len(l: &Line) -> int {
    (l.b.x - l.a.x) + (l.b.y - l.a.y)
}

// `&self` methods called through references, at any depth: matching on
// `&p` binds `q` to a `&&Point`.
fn total(p: &Point) -> int {
    match &p {
        q => p.sum() + q.sum() + q.x
    }
}

fn describe(s: &Shape) -> int {
    match s {
        Circle(c, _) => c.sum()
        Seg(l) => line_len(l)
        Empty => 0
    }
}

// Copy fields bind by value, other fields as `&mut`.
fn grow(s: &mut Shape) {
    match s {
        Circle(c, r) => {
            c.shift(1)
            println("radius was {}", r)
        }
        Seg(line) => stretch(line)
        Empty => {}
    }
}

fn read(n: &int) -> int {
    *n
}

fn read_then_set(r: &mut int) -> int {
    *r + {
        *r = 10
        1
    }
}

fn main() {
    var a = 1
    var b = 2
    swap(&mut a, &mut b)
    println("{} {}", a, b)

    bump_twice(&mut a)
    println("{}", a)

    var p = Point { x: 1, y: 2 }
    move_point(&mut p, 10, 20)
    println("{:?}", p)
    p.shift(1)
    println("{}", total(&p))

    var l = Line { a: Point { x: 0, y: 0 }, b: Point { x: 3, y: 4 } }
    stretch(&mut l)
    println("{:?} {}", l, line_len(&l))

    // Matching on `&x` and `&mut x`.
    var s = Shape.Circle(Point { x: 1, y: 1 }, 2.5)
    println("{}", describe(&s))
    grow(&mut s)
    println("{:?}", s)
    match &mut s {
        Circle(c, _) => c.x = 100
        _ => {}
    }
    if let Circle(c, r) = &s {
        println("{} {}", c.x, r)
    }
    var shapes = Shape.Seg(Line { a: Point { x: 1, y: 1 }, b: Point { x: 2, y: 2 } })
    grow(&mut shapes)
    println("{:?}", shapes)
    match &mut shapes {
        Seg(Line { a, b }) => {
            a.shift(5)
            b.x = 0
        }
        _ => {}
    }
    println("{:?} {}", shapes, describe(&shapes))
    // `while let` on `&mut x`, mutating through the binding.
    var ring = Shape.Circle(Point { x: 0, y: 0 }, 1.0)
    while let Circle(c, _) = &mut ring {
        c.shift(2)
        if c.x >= 5 {
            break
        }
    }
    println("{:?}", ring)

    // `*r` is read before the rest of the expression runs.
    var n = 4
    let got = read_then_set(&mut n)
    println("{} {}", got, n)

    // Printing references prints what they point to.
    println("{} {:?} {:?}", &a, &p, &mut b)
    println("{}", read(&(a * 2)))
}

// expect:
// 2 1
// 4
// Point { x: 11, y: 22 }
// 82
// Line { a: Point { x: -1, y: -1 }, b: Point { x: 16, y: 14 } } 32
// 2
// radius was 2.5
// Circle(Point { x: 2, y: 2 }, 2.5)
// 100 2.5
// Seg(Line { a: Point { x: 0, y: 0 }, b: Point { x: 14, y: 12 } })
// Seg(Line { a: Point { x: 5, y: 5 }, b: Point { x: 0, y: 12 } }) 2
// Circle(Point { x: 6, y: 6 }, 1.0)
// 5 10
// 4 Point { x: 12, y: 23 } 1
// 8
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `references.fe` fails to compile (E0102: `&` doesn't start an expression yet); `reference_errors.fe` reports E0101 parse errors instead of its E0310/E0302/E0219 annotations; `method_errors.fe` reports E0208 on line 10 where E0302 is expected. All other tests pass.

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_sema/src/own.rs` is new.

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index dc90c88..84d8729 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -189,6 +189,9 @@ impl<'a> FnLowerer<'a> {
             ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => {
                 self.is_place_expr(*base)
             }
+            // What a reference points to is a place, wherever the
+            // reference came from.
+            ExprKind::Deref(_) => true,
             _ => false,
         }
     }
@@ -212,19 +215,21 @@ impl<'a> FnLowerer<'a> {
                 let index = self.field_index(self.t.tcx.auto_deref(base_ty), name.sym);
                 self.deref_place_of(*base).project(Proj::Field(index))
             }
+            ExprKind::Deref(base) => self.place_of(*base).project(Proj::Deref),
             _ => self.temp_of(e),
         }
     }
 
-    /// The place of `e`, dereferenced if `e` is a reference: fields are
-    /// accessed through references automatically.
+    /// The place of `e`, dereferenced through every reference: fields and
+    /// methods are reached through references automatically.
     fn deref_place_of(&mut self, e: ExprId) -> Place {
-        let place = self.place_of(e);
-        if self.t.tcx.pointee(self.t.ty(e)).is_some() {
-            place.project(Proj::Deref)
-        } else {
-            place
+        let mut place = self.place_of(e);
+        let mut ty = self.t.ty(e);
+        while let Some((inner, _)) = self.t.tcx.pointee(ty) {
+            place = place.project(Proj::Deref);
+            ty = inner;
         }
+        place
     }
 
     /// The declaration-order index of field `sym` in struct type `ty`.
@@ -306,10 +311,15 @@ impl<'a> FnLowerer<'a> {
             | ExprKind::Unit
             | ExprKind::Name(_)
             | ExprKind::TupleField(..)
-            | ExprKind::Field(..) => {
+            | ExprKind::Field(..)
+            | ExprKind::Deref(_) => {
                 let op = self.operand(e);
                 self.assign(dest, Rvalue::Use(op), span);
             }
+            ExprKind::Ref(mutable, a) => {
+                let place = self.place_of(*a);
+                self.assign(dest, Rvalue::Ref(*mutable, place), span);
+            }
             ExprKind::Unary(ast::UnOp::Neg, a)
                 if matches!(self.m.expr(*a).kind, ExprKind::Int(_) | ExprKind::Float(_)) =>
             {
@@ -509,44 +519,36 @@ impl<'a> FnLowerer<'a> {
 
     /// The receiver argument for method `id`: the value for `self`, or a
     /// reference to the receiver for `&self` / `&mut self` (taken
-    /// automatically, as in Rust).
+    /// automatically, as in Rust). A receiver that is a reference is
+    /// dereferenced as far as needed.
     fn receiver(&mut self, id: FnId, recv: ExprId) -> Operand {
         let info = self.t.fn_info(id);
         let param_ty = info.sig.params[0];
         let recv_ty = self.t.ty(recv);
         let span = self.m.expr(recv).span;
         let kind = info.receiver.expect("method has a receiver");
-        let wanted_mut = kind == ReceiverKind::RefMut;
-        match (kind, self.t.tcx.pointee(recv_ty)) {
+        match kind {
             // Already a reference of the right kind (`self` inside another
             // method): pass it on.
-            (ReceiverKind::Ref | ReceiverKind::RefMut, Some((_, is_mut)))
-                if is_mut == wanted_mut =>
-            {
-                self.operand(recv)
-            }
-            // `&mut T` where `&T` is wanted: reborrow `&*self`.
-            (ReceiverKind::Ref | ReceiverKind::RefMut, Some(_)) => {
-                let place = self.place_of(recv).project(Proj::Deref);
-                let tmp = self.temp(param_ty);
-                self.assign(&tmp, Rvalue::Ref(wanted_mut, place), span);
-                Operand::Copy(tmp)
-            }
-            (ReceiverKind::Ref | ReceiverKind::RefMut, None) => {
-                let place = self.place_of(recv);
+            ReceiverKind::Ref | ReceiverKind::RefMut if recv_ty == param_ty => self.operand(recv),
+            // Borrow the value, reborrowing through references
+            // (`&*self` for a `&mut self` calling a `&self` method).
+            ReceiverKind::Ref | ReceiverKind::RefMut => {
+                let place = self.deref_place_of(recv);
                 let tmp = self.temp(param_ty);
+                let wanted_mut = kind == ReceiverKind::RefMut;
                 self.assign(&tmp, Rvalue::Ref(wanted_mut, place), span);
                 Operand::Copy(tmp)
             }
             // A value receiver is read before the arguments are evaluated,
             // so copy it into a temporary (`b.sum(b.bump())`).
-            (ReceiverKind::Value, Some(_)) => {
-                let place = self.place_of(recv).project(Proj::Deref);
+            ReceiverKind::Value if self.t.tcx.pointee(recv_ty).is_some() => {
+                let place = self.deref_place_of(recv);
                 let tmp = self.temp(param_ty);
                 self.assign(&tmp, Rvalue::Use(Operand::Copy(place)), span);
                 Operand::Copy(tmp)
             }
-            (ReceiverKind::Value, None) => self.stable_operand(recv),
+            ReceiverKind::Value => self.stable_operand(recv),
         }
     }
 
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index 85cfbfd..2c69c70 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -391,6 +391,80 @@ fn main() -> () {
         assert_eq!(pretty_fn(&m, &m.fns[2]), expected);
     }
 
+    #[test]
+    fn references_and_auto_deref() {
+        let src = "type P struct { x: int }
+impl P {
+    fn get(&self) -> int { self.x }
+}
+fn swap(a: &mut int, b: &mut int) {
+    let t = *a
+    *a = *b
+    *b = t
+}
+fn f(p: &mut P) -> int {
+    match &p {
+        q => q.x + q.get()
+    }
+}
+fn main() { var x = 1\n var y = 2\n swap(&mut x, &mut y) }";
+        let m = lower(src);
+        let expected = "\
+fn swap(_1: &mut i64, _2: &mut i64) -> () {
+    let _3: i64 // t
+    let _4: ()
+  bb0:
+    _3 = (*_1)
+    (*_1) = (*_2)
+    _4 = ()
+    (*_2) = _3
+    _0 = ()
+    return
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
+        let expected = "\
+fn f(_1: &mut P) -> i64 {
+    let _2: &&mut P
+    let _3: &&mut P // q
+    let _4: i64
+    let _5: i64
+    let _6: &P
+  bb0:
+    _2 = &_1
+    _3 = _2
+    _4 = (*(*_3)).0
+    _6 = &(*(*_3))
+    _5 = P.get(_6) -> bb3
+  bb1:
+    return
+  bb2:
+    unreachable
+  bb3:
+    _0 = _4 + _5
+    goto bb1
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[2]), expected);
+        let expected = "\
+fn main() -> () {
+    let _1: i64 // x
+    let _2: i64 // y
+    let _3: &mut i64
+    let _4: &mut i64
+  bb0:
+    _1 = 1
+    _2 = 2
+    _3 = &mut _1
+    _4 = &mut _2
+    _0 = swap(_3, _4) -> bb1
+  bb1:
+    return
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[3]), expected);
+    }
+
     #[test]
     fn loop_with_break_value() {
         let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index e0ed5f4..378be17 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -369,4 +369,48 @@ mod tests {
             )
         );
     }
+
+    #[test]
+    fn checks_references() {
+        // `_2: &mut i64`; `_2 = &mut _1` then `*_2 = 5` is fine.
+        let mut m = module(unit_fn(vec![], Terminator::Return));
+        let ref_ty = m.tcx.intern(TyKind::Ref(true, Ty::I64));
+        let f = &mut m.fns[0];
+        f.locals.push(LocalDecl {
+            ty: ref_ty,
+            name: None,
+        });
+        let deref = Place::local(Local(2)).project(Proj::Deref);
+        f.blocks[0].stmts = vec![
+            assign(2, Rvalue::Ref(true, Place::local(Local(1)))),
+            Statement {
+                kind: StatementKind::Assign(
+                    deref,
+                    Rvalue::Use(Operand::Const(Const::Int(5), Ty::I64)),
+                ),
+                span: Span::new(0, 0),
+            },
+        ];
+        assert_eq!(validate(&m), Ok(()));
+        // A shared reference doesn't fit a `&mut` local.
+        m.tcx.intern(TyKind::Ref(false, Ty::I64));
+        m.fns[0].blocks[0].stmts[0] = assign(2, Rvalue::Ref(false, Place::local(Local(1))));
+        assert_eq!(
+            validate(&m),
+            Err(
+                "invalid FIR in `main`: bb0: assigned value has type `&i64`, expected `&mut i64`"
+                    .into()
+            )
+        );
+        // Only references can be dereferenced.
+        let bad = Place::local(Local(1)).project(Proj::Deref);
+        m.fns[0].blocks[0].stmts = vec![assign(0, Rvalue::Use(Operand::Copy(bad)))];
+        assert_eq!(
+            validate(&m),
+            Err(
+                "invalid FIR in `main`: bb0: projection Deref does not apply to `i64` in `(*_1)`"
+                    .into()
+            )
+        );
+    }
 }
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index e7ee329..a481e4e 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -7,6 +7,7 @@ use ferro_diag::{Diagnostic, Diagnostics, Span};
 use ferro_syntax::ast::*;
 use ferro_syntax::{Interner, Symbol};
 
+use crate::own::TypePos;
 use crate::{
     AdtDef, AdtId, AdtKind, FieldDef, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, Tables,
     Ty, TyKind, VariantDef,
@@ -110,6 +111,13 @@ impl Checker<'_> {
                 let elems = elems.iter().map(|e| self.resolve_type(e)).collect();
                 self.t.tcx.intern(TyKind::Tuple(elems))
             }
+            TypeExprKind::Ref(mutable, inner) => {
+                let inner = self.resolve_type(inner);
+                if inner == Ty::ERROR {
+                    return Ty::ERROR;
+                }
+                self.t.tcx.intern(TyKind::Ref(*mutable, inner))
+            }
             &TypeExprKind::Named(sym) if self.name(sym) == "Self" => match self.self_ty {
                 Some(ty) => ty,
                 None => {
@@ -255,7 +263,7 @@ impl Checker<'_> {
                 );
                 continue;
             }
-            let ty = self.resolve_type(&f.ty);
+            let ty = self.resolve_type_at(&f.ty, TypePos::Field);
             fields.push(FieldDef {
                 name: self.name(f.name.sym).to_string(),
                 sym: f.name.sym,
@@ -400,14 +408,14 @@ impl Checker<'_> {
             param_locals.push(self.new_local(Ident { sym, span: r.span }, ty, false));
         }
         for p in &f.params {
-            let ty = self.resolve_type(&p.ty);
+            let ty = self.resolve_type_at(&p.ty, TypePos::Param);
             params.push(ty);
             param_locals.push(self.new_local(p.name, ty, false));
         }
         let ret = f
             .ret
             .as_ref()
-            .map(|t| self.resolve_type(t))
+            .map(|t| self.resolve_type_at(t, TypePos::Return))
             .unwrap_or(Ty::UNIT);
         for (j, p) in f.params.iter().enumerate() {
             if let Some(first) = f.params[..j].iter().find(|q| q.name.sym == p.name.sym) {
@@ -472,6 +480,7 @@ impl Checker<'_> {
         let body_ty = self.block(&f.body, Some(info.sig.ret));
         let span = f.body.tail.map(|t| self.span(t)).unwrap_or(f.body.span);
         self.coerce(body_ty, info.sig.ret, span);
+        self.check_ref_escapes(&f.body);
     }
 
     // ----- helpers -------------------------------------------------------
@@ -521,7 +530,7 @@ impl Checker<'_> {
                 } => {
                     let local_ty = match ty {
                         Some(t) => {
-                            let ann = self.resolve_type(t);
+                            let ann = self.resolve_type_at(t, TypePos::Let);
                             let init_ty = self.expect(*init, ann);
                             if init_ty == Ty::NEVER {
                                 diverges = true;
@@ -911,7 +920,7 @@ impl Counter {
             codes(
                 "type P struct { x: int }\nimpl P {\n fn f(&self) { self.x = 1 }\n}\nfn main() {}"
             ),
-            ["E0208"]
+            ["E0302"]
         );
         assert_eq!(
             codes(
@@ -925,6 +934,136 @@ impl Counter {
         );
     }
 
+    const POINT: &str = "type P struct { x: int, y: int }
+impl P {
+    fn sum(&self) -> int { self.x + self.y }
+    fn shift(&mut self) { self.x += 1 }
+}
+type L struct { a: P, b: P }
+";
+
+    fn with_point(src: &str) -> Vec<&'static str> {
+        codes(&format!("{POINT}{src}\nfn main() {{}}"))
+    }
+
+    #[test]
+    fn references() {
+        ok(&format!(
+            "{POINT}fn swap(a: &mut int, b: &mut int) {{ let t = *a\n *a = *b\n *b = t }}\nfn main() {{ var x = 1\n var y = 2\n swap(&mut x, &mut y) }}"
+        ));
+        // Auto-deref through any number of references, for fields and methods.
+        assert_eq!(
+            with_point(
+                "fn f(l: &mut L) -> int { l.a.x += 1\n l.b.shift()\n match &l { m => m.a.sum() + m.b.x } }"
+            ),
+            Vec::<&str>::new()
+        );
+        // `&mut self` methods reborrow through `&mut`.
+        assert_eq!(
+            with_point("fn f(p: &mut P) { p.shift()\n let _ = p.sum() }"),
+            Vec::<&str>::new()
+        );
+        // The expected pointee type flows into the operand of `&`.
+        assert_eq!(
+            codes("fn f(x: &u8) {}\nfn main() { f(&200) }"),
+            Vec::<&str>::new()
+        );
+        // References are printed as what they point to.
+        assert_eq!(
+            with_point("fn f(p: &P, n: &mut int) { println(\"{:?} {}\", p, n) }"),
+            Vec::<&str>::new()
+        );
+        assert_eq!(body_codes("let x = 1\n let _ = *x"), ["E0219"]);
+        assert_eq!(
+            codes("fn f(a: &int, b: &int) -> bool { a == b }\nfn main() {}"),
+            ["E0219"]
+        );
+        assert_eq!(codes("fn f(a: &int) -> int { a }\nfn main() {}"), ["E0202"]);
+    }
+
+    #[test]
+    fn references_must_not_escape() {
+        assert_eq!(
+            codes("fn f() -> &int { panic(\"\") }\nfn main() {}"),
+            ["E0310"]
+        );
+        assert_eq!(codes("type S struct { r: &int }\nfn main() {}"), ["E0310"]);
+        assert_eq!(
+            codes("type E enum { V(r: &mut int) }\nfn main() {}"),
+            ["E0310"]
+        );
+        assert_eq!(codes("fn f(r: &&int) {}\nfn main() {}"), ["E0310"]);
+        assert_eq!(codes("fn f(r: (int, &int)) {}\nfn main() {}"), ["E0310"]);
+        assert_eq!(codes("fn f(r: &(int, &int)) {}\nfn main() {}"), ["E0310"]);
+        assert_eq!(
+            codes("fn f(r: &int) { let _: &int = r }\nfn main() {}"),
+            ["E0310"]
+        );
+        assert_eq!(body_codes("var x = 1\n let _ = &x"), ["E0310"]);
+        assert_eq!(body_codes("var x = 1\n let _ = (&mut x, 1)"), ["E0310"]);
+        assert_eq!(
+            codes("fn f(r: &int) { let _ = (r, 1) }\nfn main() {}"),
+            ["E0310"]
+        );
+        assert_eq!(
+            codes("fn f(r: &int) { let s = r }\nfn main() {}"),
+            ["E0310"]
+        );
+        assert_eq!(
+            with_point("fn f(l: &L) { let L { a, b: _ } = l }"),
+            ["E0310"]
+        );
+        assert_eq!(with_point("fn f(p: P) -> int { (&p).sum() }"), ["E0310"]);
+        // Call arguments, scrutinees and match bindings may hold references.
+        assert_eq!(
+            with_point(
+                "fn g(p: &P) {}\nfn f(l: &L) { g(&l.a)\n match &l.a { q => g(q) }\n match l { L { a, .. } => g(a) }\n println(\"{}\", &l.a.x) }"
+            ),
+            Vec::<&str>::new()
+        );
+        // Copy fields bind by value through a reference, so `let` may
+        // destructure one.
+        assert_eq!(
+            with_point("fn f(p: &P) -> int { let P { x, y } = p\n x + y }"),
+            Vec::<&str>::new()
+        );
+    }
+
+    #[test]
+    fn mutation_through_references() {
+        assert_eq!(codes("fn f(r: &int) { *r = 1 }\nfn main() {}"), ["E0302"]);
+        assert_eq!(codes("fn f(r: &int) { *r += 1 }\nfn main() {}"), ["E0302"]);
+        assert_eq!(with_point("fn f(p: &P) { p.x = 1 }"), ["E0302"]);
+        assert_eq!(with_point("fn f(l: &L) { l.a.shift() }"), ["E0302"]);
+        assert_eq!(
+            with_point("fn g(r: &mut int) {}\nfn f(p: &P) { g(&mut p.x) }"),
+            ["E0302"]
+        );
+        assert_eq!(
+            codes("fn g(r: &mut int) {}\nfn main() { let x = 1\n g(&mut x) }"),
+            ["E0302"]
+        );
+        // The parameter itself isn't `var`, but what it points to is mutable.
+        assert_eq!(
+            codes(
+                "fn g(r: &mut int) {}\nfn f(r: &mut int) { *r = 2\n g(r)\n g(&mut *r) }\nfn main() {}"
+            ),
+            Vec::<&str>::new()
+        );
+        // A `&` anywhere on the way makes the place read-only.
+        assert_eq!(
+            with_point("fn f(l: &mut L) { match &l { m => m.a.x = 1 } }"),
+            ["E0302"]
+        );
+        // A temporary may always be borrowed mutably.
+        assert_eq!(
+            codes("fn g(r: &mut int) {}\nfn main() { g(&mut 5) }"),
+            Vec::<&str>::new()
+        );
+        // Plain assignment to a `let` is still E0208.
+        assert_eq!(body_codes("let x = 1\n x = 2"), ["E0208"]);
+    }
+
     #[test]
     fn impl_errors() {
         assert_eq!(codes("impl Nope {}\nfn main() {}"), ["E0204"]);
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index f068ff6..5bca81f 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -82,6 +82,8 @@ impl Checker<'_> {
             ExprKind::Unit => Ty::UNIT,
             ExprKind::Name(sym) => self.name_expr(e, *sym, expected),
             ExprKind::Unary(op, a) => self.unary(e, *op, *a, expected),
+            ExprKind::Ref(mutable, a) => self.ref_expr(*mutable, *a, expected),
+            ExprKind::Deref(a) => self.deref_expr(e, *a),
             ExprKind::Binary(op, a, b) => self.binary(e, *op, *a, *b, expected),
             ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
             ExprKind::Call(callee, args) => self.call(e, *callee, args, expected),
@@ -408,8 +410,9 @@ impl Checker<'_> {
     }
 
     /// Whether the place expression `e` may be assigned or mutably
-    /// borrowed. Fields reached through a reference take the reference's
-    /// mutability; otherwise the root variable decides.
+    /// borrowed. Places reached through references (`*r`, or a field
+    /// through auto-deref) are mutable only if every reference on the way
+    /// is `&mut`; otherwise the root variable decides.
     pub(crate) fn place_mutability(&self, e: ExprId) -> PlaceMut {
         match &self.m.expr(e).kind {
             ExprKind::Name(_) => match self.t.res.get(&e) {
@@ -417,16 +420,30 @@ impl Checker<'_> {
                 _ => PlaceMut::NotPlace,
             },
             ExprKind::TupleField(base, _, _) | ExprKind::Field(base, _) => {
-                match self.t.tcx.pointee(self.t.ty(*base)) {
-                    Some((_, mutable)) => PlaceMut::BehindRef(mutable),
+                match self.t.tcx.deref_mutability(self.t.ty(*base)) {
+                    Some(mutable) => PlaceMut::BehindRef(mutable),
                     None => self.place_mutability(*base),
                 }
             }
+            ExprKind::Deref(base) => match self.t.tcx.pointee(self.t.ty(*base)) {
+                Some((_, mutable)) => PlaceMut::BehindRef(mutable),
+                None => PlaceMut::NotPlace,
+            },
             _ => PlaceMut::NotPlace,
         }
     }
 
-    /// A short description of a place for messages: `p`, `self.x`, `t.0`.
+    /// True for the expression forms that can name a place: `x`, `x.f`,
+    /// `x.0` and `*r`.
+    fn is_place_form(&self, e: ExprId) -> bool {
+        matches!(
+            self.m.expr(e).kind,
+            ExprKind::Name(_) | ExprKind::Field(..) | ExprKind::TupleField(..) | ExprKind::Deref(_)
+        )
+    }
+
+    /// A short description of a place for messages: `p`, `self.x`, `t.0`,
+    /// `*r`.
     fn place_text(&self, e: ExprId) -> String {
         match &self.m.expr(e).kind {
             ExprKind::Name(sym) => self.name(*sym).to_string(),
@@ -434,16 +451,83 @@ impl Checker<'_> {
                 format!("{}.{}", self.place_text(*base), self.name(name.sym))
             }
             ExprKind::TupleField(base, i, _) => format!("{}.{i}", self.place_text(*base)),
+            ExprKind::Deref(base) => format!("*{}", self.place_text(*base)),
             _ => "this value".to_string(),
         }
     }
 
+    /// The root variable of a place expression, if it has one: `p` for
+    /// `p.x.y` and `*p`.
+    fn place_root(&self, e: ExprId) -> Option<LocalId> {
+        match &self.m.expr(e).kind {
+            ExprKind::Name(_) => match self.t.res.get(&e) {
+                Some(Res::Local(l)) => Some(*l),
+                _ => None,
+            },
+            ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) | ExprKind::Deref(base) => {
+                self.place_root(*base)
+            }
+            _ => None,
+        }
+    }
+
+    /// A hint for mutating through a `&` reference: methods should take
+    /// `&mut self`, functions `&mut T`.
+    fn behind_ref_hint(&self, e: ExprId) -> String {
+        let root = self.place_root(e);
+        let is_param = root.is_some_and(|l| self.t.fns.iter().any(|f| f.params.contains(&l)));
+        match root {
+            Some(l) if is_param && self.name(self.t.local(l).name) == "self" => {
+                "take `&mut self` to modify the value in a method".to_string()
+            }
+            Some(l) if is_param => format!(
+                "give `{}` a `&mut` type to modify what it points to",
+                self.name(self.t.local(l).name)
+            ),
+            _ => "a `&` reference only allows reading; borrow with `&mut` to modify".to_string(),
+        }
+    }
+
+    /// `&a` or `&mut a`. The expected pointee type flows into `a`, so
+    /// `f(&1)` works for an `&u8` parameter. `&mut` needs a place that may
+    /// be mutated (E0302); a value that isn't a place is borrowed from a
+    /// temporary.
+    fn ref_expr(&mut self, mutable: bool, a: ExprId, expected: Option<Ty>) -> Ty {
+        let hint = expected.and_then(|t| self.t.tcx.pointee(t)).map(|(t, _)| t);
+        let ty = self.expr_with(a, hint);
+        if mutable {
+            self.check_mut_borrow(a, false);
+        }
+        if matches!(ty, Ty::ERROR | Ty::NEVER) {
+            return ty;
+        }
+        self.t.tcx.intern(TyKind::Ref(mutable, ty))
+    }
+
+    /// `*a`: the value `a` points to (E0219 if `a` isn't a reference).
+    fn deref_expr(&mut self, e: ExprId, a: ExprId) -> Ty {
+        let ty = self.expr(a);
+        if matches!(ty, Ty::ERROR | Ty::NEVER) {
+            return ty;
+        }
+        match self.t.tcx.pointee(ty) {
+            Some((inner, _)) => inner,
+            None => {
+                let span = self.span(e);
+                let msg = format!("type `{}` cannot be dereferenced", self.ty_name(ty));
+                self.err(
+                    Diagnostic::error("E0219", msg)
+                        .primary(span, "`*` needs a reference")
+                        .hint("only `&T` and `&mut T` values can be dereferenced"),
+                );
+                Ty::ERROR
+            }
+        }
+    }
+
     fn assign(&mut self, op: Option<BinOp>, lhs: ExprId, rhs: ExprId) -> Ty {
         let lhs_span = self.span(lhs);
-        let is_place = matches!(
-            self.m.expr(lhs).kind,
-            ExprKind::Name(_) | ExprKind::Field(..) | ExprKind::TupleField(..)
-        );
+        let is_place = self.is_place_form(lhs);
         let lhs_ty = if is_place { self.expr(lhs) } else { Ty::ERROR };
         match self.place_mutability(lhs) {
             PlaceMut::NotPlace if !is_place || lhs_ty != Ty::ERROR => {
@@ -473,9 +557,9 @@ impl Checker<'_> {
                     self.place_text(lhs)
                 );
                 self.err(
-                    Diagnostic::error("E0208", msg)
-                        .primary(lhs_span, "cannot assign")
-                        .hint("take `&mut self` to modify fields in a method"),
+                    Diagnostic::error("E0302", msg)
+                        .primary(lhs_span, "cannot assign through a `&` reference")
+                        .hint(self.behind_ref_hint(lhs)),
                 );
             }
             _ => {}
@@ -887,7 +971,7 @@ impl Checker<'_> {
                 return Ty::ERROR;
             };
             if receiver == ReceiverKind::RefMut {
-                self.check_mut_receiver(recv);
+                self.check_mut_borrow(recv, true);
             }
             let what = format!("method `{method}`");
             self.check_call_args(e, &what, &info.sig.params[1..], args);
@@ -957,11 +1041,15 @@ impl Checker<'_> {
         info.sig.ret
     }
 
-    /// A `&mut self` method needs a receiver that may be mutated (E0302).
-    fn check_mut_receiver(&mut self, recv: ExprId) {
+    /// `&mut e`, and the receiver of a `&mut self` method, need a place
+    /// that may be mutated (E0302). A receiver that is a reference is
+    /// reborrowed (`r.bump()` borrows `*r`), so only the references
+    /// matter. Values that aren't places (temporaries) may always be
+    /// borrowed.
+    fn check_mut_borrow(&mut self, recv: ExprId, is_receiver: bool) {
         let span = self.span(recv);
         let recv_ty = self.t.ty(recv);
-        if let Some((_, mutable)) = self.t.tcx.pointee(recv_ty) {
+        if is_receiver && let Some(mutable) = self.t.tcx.deref_mutability(recv_ty) {
             if !mutable {
                 let msg = format!(
                     "cannot borrow `*{}` as mutable, as it is behind a `&` reference",
@@ -969,8 +1057,8 @@ impl Checker<'_> {
                 );
                 self.err(
                     Diagnostic::error("E0302", msg)
-                        .primary(span, "")
-                        .hint("take `&mut self` instead"),
+                        .primary(span, "behind a `&` reference")
+                        .hint(self.behind_ref_hint(recv)),
                 );
             }
             return;
@@ -984,7 +1072,7 @@ impl Checker<'_> {
                 );
                 self.err(
                     Diagnostic::error("E0302", msg)
-                        .primary(span, "")
+                        .primary(span, "cannot borrow as mutable")
                         .secondary(info.span, "declared here")
                         .hint(self.immutable_hint(l)),
                 );
@@ -994,7 +1082,11 @@ impl Checker<'_> {
                     "cannot borrow `{}` as mutable, as it is behind a `&` reference",
                     self.place_text(recv)
                 );
-                self.err(Diagnostic::error("E0302", msg).primary(span, ""));
+                self.err(
+                    Diagnostic::error("E0302", msg)
+                        .primary(span, "behind a `&` reference")
+                        .hint(self.behind_ref_hint(recv)),
+                );
             }
             // Temporaries, `var`s and places behind `&mut` are fine.
             _ => {}
@@ -1097,10 +1189,11 @@ impl Checker<'_> {
         Ty::UNIT
     }
 
-    /// Types that `{}` can print: numbers, `bool` and `char`.
+    /// Types that `{}` can print: numbers, `bool` and `char`, and
+    /// references to them (which print what they point to).
     fn displayable(&self, ty: Ty) -> bool {
         matches!(
-            self.t.tcx.kind(ty),
+            self.t.tcx.kind(self.t.tcx.auto_deref(ty)),
             TyKind::Int(_)
                 | TyKind::Float(_)
                 | TyKind::Bool
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 7cfc236..9542e10 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -5,6 +5,7 @@ mod check;
 mod exhaust;
 mod expr;
 pub mod format;
+mod own;
 mod pat;
 mod tables;
 mod ty;
```

Create `crates/ferro_sema/src/own.rs`:

```rust
//! Ownership rules that need only the AST and its types: where references
//! may appear (E0310). References live only in parameters and in the
//! bindings of `match`, `if let` and `while let`, so no reference outlives
//! the call or match it was made for, and no lifetimes are needed.

use ferro_diag::Diagnostic;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{Builtin, MethodRes, Res, Ty};

/// Where a type is written, for the E0310 checks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypePos {
    Param,
    Return,
    Field,
    Let,
}

const ESCAPE_HINT: &str =
    "references can only be parameters; return and store values, not references to them";

impl Checker<'_> {
    /// Resolves a type written at `pos`. A reference type is allowed only
    /// as the whole type of a parameter; anywhere else it is E0310, and the
    /// type becomes the error type so its uses don't report again.
    pub(crate) fn resolve_type_at(&mut self, t: &TypeExpr, pos: TypePos) -> Ty {
        let ty = self.resolve_type(t);
        let ok = match (&t.kind, pos) {
            (TypeExprKind::Ref(_, inner), TypePos::Param) => {
                self.reject_ref_types(inner, "a reference can't point to another reference")
            }
            (_, TypePos::Param) => self.reject_ref_types(t, ""),
            (_, TypePos::Return) => self.reject_ref_types(t, "a function can't return a reference"),
            (_, TypePos::Field) => self.reject_ref_types(t, "a field can't hold a reference"),
            (_, TypePos::Let) => self.reject_ref_types(t, "a variable can't hold a reference"),
        };
        if ok { ty } else { Ty::ERROR }
    }

    /// Reports E0310 for every outermost reference type in `t`, with
    /// message `what` (references inside tuples get their own message).
    /// Returns true if there were none.
    fn reject_ref_types(&mut self, t: &TypeExpr, what: &str) -> bool {
        match &t.kind {
            TypeExprKind::Ref(..) => {
                self.err(
                    Diagnostic::error("E0310", what.to_string())
                        .primary(t.span, "reference type not allowed here")
                        .hint(ESCAPE_HINT),
                );
                false
            }
            TypeExprKind::Tuple(elems) => {
                let mut ok = true;
                for e in elems {
                    ok &= self.reject_ref_types(e, "a tuple can't hold a reference");
                }
                ok
            }
            TypeExprKind::Named(_) | TypeExprKind::Unit => true,
        }
    }

    /// Reports references that could outlive the call or match they were
    /// made for (E0310): `&`/`&mut` anywhere but a call argument or the
    /// scrutinee of `match`, `if let` or `while let`, and tuples and
    /// `let`/`var` variables that would hold a reference.
    pub(crate) fn check_ref_escapes(&mut self, body: &Block) {
        self.escapes_in_block(body);
    }

    /// Returns true if it reported an error.
    fn escapes_in_block(&mut self, b: &Block) -> bool {
        let mut reported = false;
        for stmt in &b.stmts {
            reported |= match stmt {
                Stmt::Let { pat, init, .. } => {
                    // One error per statement: `let y = &x` is reported at
                    // the `&`, not again at `y`.
                    self.escapes_in(*init, false) || self.ref_bindings(*pat)
                }
                Stmt::Expr(e) => self.escapes_in(*e, false),
            };
        }
        if let Some(tail) = b.tail {
            reported |= self.escapes_in(tail, false);
        }
        reported
    }

    /// Checks `e`; `allowed` says whether `e` may be a `&`/`&mut`
    /// expression. Returns true if it reported an error.
    fn escapes_in(&mut self, e: ExprId, allowed: bool) -> bool {
        let span = self.span(e);
        match &self.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::Error => false,
            ExprKind::Ref(_, a) => {
                let here = !allowed;
                if here {
                    self.err(
                        Diagnostic::error("E0310", "a reference can't be created here")
                            .primary(span, "only allowed as a call argument or a `match` scrutinee")
                            .hint("pass `&x` or `&mut x` straight to a function or method, or match on it with `match`, `if let` or `while let`"),
                    );
                }
                self.escapes_in(*a, false) || here
            }
            ExprKind::Unary(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _) => self.escapes_in(*a, false),
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) => {
                self.escapes_in(*a, false) | self.escapes_in(*b, false)
            }
            ExprKind::Call(callee, args) => {
                let is_call = !self.t.variant.contains_key(&e)
                    && matches!(
                        self.t.res.get(callee),
                        Some(Res::Fn(_))
                            | Some(Res::Builtin(
                                Builtin::Print | Builtin::Println | Builtin::Eprintln
                            ))
                    );
                self.escapes_in_all(args, is_call)
            }
            ExprKind::MethodCall(recv, _, args) => {
                let is_call = matches!(
                    self.t.method.get(&e),
                    Some(MethodRes::Method(_) | MethodRes::Assoc(_))
                );
                self.escapes_in(*recv, false) | self.escapes_in_all(args, is_call)
            }
            ExprKind::Tuple(elems) => {
                let mut reported = false;
                for &el in elems {
                    if self.escapes_in(el, false) {
                        reported = true;
                    } else if self.t.tcx.contains_ref(self.t.ty(el)) {
                        let msg = format!("this element is a `{}`", self.ty_name(self.t.ty(el)));
                        let span = self.span(el);
                        self.err(
                            Diagnostic::error("E0310", "a tuple can't hold a reference")
                                .primary(span, msg)
                                .hint(ESCAPE_HINT),
                        );
                        reported = true;
                    }
                }
                reported
            }
            ExprKind::StructLit(_, fields) => fields
                .iter()
                .fold(false, |r, f| self.escapes_in(f.value, false) | r),
            ExprKind::If(cond, then, els) => {
                self.escapes_in(*cond, false)
                    | self.escapes_in_block(then)
                    | els.is_some_and(|e| self.escapes_in(e, false))
            }
            ExprKind::IfLet(_, scrut, then, els) => {
                self.escapes_in(*scrut, true)
                    | self.escapes_in_block(then)
                    | els.is_some_and(|e| self.escapes_in(e, false))
            }
            ExprKind::WhileLet(_, scrut, body) => {
                self.escapes_in(*scrut, true) | self.escapes_in_block(body)
            }
            ExprKind::Match(scrut, arms) => {
                let mut reported = self.escapes_in(*scrut, true);
                for arm in arms {
                    if let Some(g) = arm.guard {
                        reported |= self.escapes_in(g, false);
                    }
                    reported |= self.escapes_in(arm.body, false);
                }
                reported
            }
            ExprKind::While(cond, body) => {
                self.escapes_in(*cond, false) | self.escapes_in_block(body)
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.escapes_in_block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                v.is_some_and(|v| self.escapes_in(v, false))
            }
        }
    }

    fn escapes_in_all(&mut self, es: &[ExprId], allowed: bool) -> bool {
        es.iter()
            .fold(false, |r, e| self.escapes_in(*e, allowed) | r)
    }

    /// E0310 for each variable bound by the `let` pattern `p` whose type
    /// holds a reference. Returns true if it reported an error.
    fn ref_bindings(&mut self, p: PatId) -> bool {
        let subs: Vec<PatId> = match &self.m.pat(p).kind {
            PatKind::Binding(name) => {
                let name = *name;
                let Some(&local) = self.t.pat_local.get(&p) else {
                    return false;
                };
                let ty = self.t.local(local).ty;
                if !self.t.tcx.contains_ref(ty) {
                    return false;
                }
                let label = format!(
                    "`{}` would have type `{}`",
                    self.name(name.sym),
                    self.ty_name(ty)
                );
                self.err(
                    Diagnostic::error("E0310", "a variable can't hold a reference")
                        .primary(name.span, label)
                        .hint("use the reference where it is, or bind it in a `match` arm"),
                );
                return true;
            }
            PatKind::Tuple(elems) => elems.clone(),
            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
            // The alternatives bind the same variables.
            PatKind::Or(alts) => alts[..1].to_vec(),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
        };
        subs.into_iter()
            .fold(false, |r, s| self.ref_bindings(s) | r)
    }
}
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index f78ea50..8eba7fc 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -109,8 +109,8 @@ pub enum TyKind {
     Tuple(Vec<Ty>),
     /// A user-defined struct.
     Adt(AdtId),
-    /// `&T` (`false`) or `&mut T` (`true`). In this version only method
-    /// receivers have reference types.
+    /// `&T` (`false`) or `&mut T` (`true`). References are values, but
+    /// they may only live in parameters and pattern bindings (E0310).
     Ref(bool, Ty),
     Never,
     Error,
@@ -298,9 +298,34 @@ impl TyCtx {
         }
     }
 
-    /// `ty` with one level of reference removed, if it is a reference.
-    pub fn auto_deref(&self, ty: Ty) -> Ty {
-        self.pointee(ty).map_or(ty, |(inner, _)| inner)
+    /// `ty` with every level of reference removed: field access and
+    /// method calls look through any number of references.
+    pub fn auto_deref(&self, mut ty: Ty) -> Ty {
+        while let Some((inner, _)) = self.pointee(ty) {
+            ty = inner;
+        }
+        ty
+    }
+
+    /// Whether a place reached by auto-deref through `ty` may be mutated:
+    /// `None` if `ty` is not a reference, otherwise true only if every
+    /// level is `&mut`.
+    pub fn deref_mutability(&self, mut ty: Ty) -> Option<bool> {
+        let mut result = None;
+        while let Some((inner, mutable)) = self.pointee(ty) {
+            result = Some(result.unwrap_or(true) && mutable);
+            ty = inner;
+        }
+        result
+    }
+
+    /// True if a value of type `ty` holds a reference anywhere.
+    pub fn contains_ref(&self, ty: Ty) -> bool {
+        match self.kind(ty) {
+            TyKind::Ref(..) => true,
+            TyKind::Tuple(elems) => elems.iter().any(|t| self.contains_ref(*t)),
+            _ => false,
+        }
     }
 
     pub fn kind(&self, ty: Ty) -> &TyKind {
@@ -315,7 +340,7 @@ impl TyCtx {
     }
 
     /// True for types whose values are copied rather than moved: scalars,
-    /// `()`, and tuples made only of such types.
+    /// `()`, references, and tuples made only of such types.
     pub fn is_copy(&self, ty: Ty) -> bool {
         match self.kind(ty) {
             TyKind::Int(_)
@@ -324,9 +349,10 @@ impl TyCtx {
             | TyKind::Char
             | TyKind::Unit
             | TyKind::Never
-            | TyKind::Error => true,
+            | TyKind::Error
+            | TyKind::Ref(..) => true,
             TyKind::Tuple(elems) => elems.iter().all(|t| self.is_copy(*t)),
-            TyKind::Adt(_) | TyKind::Ref(..) => false,
+            TyKind::Adt(_) => false,
         }
     }
 
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index f16b3d1..b3386a1 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -137,6 +137,8 @@ pub enum TypeExprKind {
     Unit,
     /// `(A, B)`; `(A,)` is a one-element tuple.
     Tuple(Vec<TypeExpr>),
+    /// `&T` (`false`) or `&mut T` (`true`).
+    Ref(bool, Box<TypeExpr>),
 }
 
 #[derive(Debug)]
@@ -242,6 +244,10 @@ pub enum ExprKind {
     Unit,
     Name(Symbol),
     Unary(UnOp, ExprId),
+    /// `&e` (`false`) or `&mut e` (`true`).
+    Ref(bool, ExprId),
+    /// `*e`: the value a reference points to.
+    Deref(ExprId),
     Binary(BinOp, ExprId, ExprId),
     /// `lhs = rhs` (op is `None`) or `lhs op= rhs`.
     Assign(Option<BinOp>, ExprId, ExprId),
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index 044192f..eee4c20 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -103,6 +103,8 @@ impl Dumper<'_> {
                     format!("({})", elems.join(", "))
                 }
             }
+            TypeExprKind::Ref(false, inner) => format!("&{}", self.ty(inner)),
+            TypeExprKind::Ref(true, inner) => format!("&mut {}", self.ty(inner)),
         }
     }
 
@@ -198,6 +200,9 @@ impl Dumper<'_> {
             ExprKind::Unit => "()".to_string(),
             ExprKind::Name(s) => self.name(*s).to_string(),
             ExprKind::Unary(op, a) => format!("({} {})", op.as_str(), self.expr(*a)),
+            ExprKind::Ref(false, a) => format!("(& {})", self.expr(*a)),
+            ExprKind::Ref(true, a) => format!("(&mut {})", self.expr(*a)),
+            ExprKind::Deref(a) => format!("(* {})", self.expr(*a)),
             ExprKind::Binary(op, a, b) => {
                 format!("({} {} {})", op.as_str(), self.expr(*a), self.expr(*b))
             }
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index c1843c0..e71f544 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -403,6 +403,16 @@ impl Parser<'_> {
         matches!(tok, TokenKind::Ident(sym) if *sym == self.mut_sym)
     }
 
+    /// Consumes `mut` after `&`, if present.
+    fn eat_mut(&mut self) -> bool {
+        if self.is_mut(self.peek()) {
+            self.bump();
+            true
+        } else {
+            false
+        }
+    }
+
     fn parse_fn(&mut self) -> Option<FnDecl> {
         let start = self.expect(TokenKind::Fn)?;
         let name = self.expect_ident("a function name")?;
@@ -452,6 +462,26 @@ impl Parser<'_> {
 
     fn parse_type(&mut self) -> Option<TypeExpr> {
         match *self.peek() {
+            // `&&T` is `& &T`: the lexer reads `&&` as one token.
+            TokenKind::Amp | TokenKind::AndAnd => {
+                let double = self.at(&TokenKind::AndAnd);
+                let start = self.bump().span;
+                let mutable = self.eat_mut();
+                let inner = self.parse_type()?;
+                let span = start.to(inner.span);
+                let ty = TypeExpr {
+                    kind: TypeExprKind::Ref(mutable, Box::new(inner)),
+                    span: if double { second_amp(span) } else { span },
+                };
+                Some(if double {
+                    TypeExpr {
+                        kind: TypeExprKind::Ref(false, Box::new(ty)),
+                        span,
+                    }
+                } else {
+                    ty
+                })
+            }
             TokenKind::SelfType => {
                 let span = self.bump().span;
                 Some(TypeExpr {
@@ -921,6 +951,13 @@ impl Parser<'_> {
         let op = match self.peek() {
             TokenKind::Minus => UnOp::Neg,
             TokenKind::Not => UnOp::Not,
+            TokenKind::Star => {
+                let start = self.bump().span;
+                let operand = self.parse_unary()?;
+                let span = start.to(self.span_of(operand));
+                return Some(self.alloc(ExprKind::Deref(operand), span));
+            }
+            TokenKind::Amp | TokenKind::AndAnd => return self.parse_ref(),
             _ => return self.parse_postfix(),
         };
         let start = self.bump().span;
@@ -929,6 +966,23 @@ impl Parser<'_> {
         Some(self.alloc(ExprKind::Unary(op, operand), span))
     }
 
+    /// `&e` or `&mut e`; `&&e` is `& &e` (the lexer reads `&&` as one
+    /// token).
+    fn parse_ref(&mut self) -> Option<ExprId> {
+        let double = self.at(&TokenKind::AndAnd);
+        let start = self.bump().span;
+        let mutable = self.eat_mut();
+        let operand = self.parse_unary()?;
+        let span = start.to(self.span_of(operand));
+        let inner_span = if double { second_amp(span) } else { span };
+        let inner = self.alloc(ExprKind::Ref(mutable, operand), inner_span);
+        Some(if double {
+            self.alloc(ExprKind::Ref(false, inner), span)
+        } else {
+            inner
+        })
+    }
+
     fn parse_postfix(&mut self) -> Option<ExprId> {
         let mut expr = self.parse_primary()?;
         loop {
@@ -1149,6 +1203,12 @@ impl Parser<'_> {
     }
 }
 
+/// For `&&x` (or `&&T`), which starts with one `&&` token: the span of
+/// the inner `&x`, which starts at the second `&`.
+fn second_amp(span: Span) -> Span {
+    Span::new(span.lo + 1, span.hi)
+}
+
 #[cfg(test)]
 mod tests {
     use super::*;
@@ -1311,6 +1371,33 @@ mod tests {
         assert_eq!(codes, vec!["E0101"]);
     }
 
+    #[test]
+    fn references() {
+        assert_eq!(
+            ok("fn f(a: &int, b: &mut P, c: &&mut (int, bool)) {}"),
+            "(fn f (a: &int b: &mut P c: &&mut (int, bool)) (block))"
+        );
+        assert_eq!(
+            body("swap(&mut a, &b.x)"),
+            "(block => (call swap (&mut a) (& (. b x))))"
+        );
+        // Prefix operators bind tighter than binary ones and looser than
+        // postfix ones.
+        assert_eq!(body("*r + *s.x"), "(block => (+ (* r) (* (. s x))))");
+        assert_eq!(body("-*r * 2"), "(block => (* (- (* r)) 2))");
+        assert_eq!(body("*r = 1"), "(block => (= (* r) 1))");
+        assert_eq!(body("**r += 1"), "(block => (+= (* (* r)) 1))");
+        assert_eq!(body("&&x"), "(block => (& (& x)))");
+        assert_eq!(body("&&mut x"), "(block => (& (&mut x)))");
+        assert_eq!(body("a & &b"), "(block => (& a (& b)))");
+        assert_eq!(
+            body("match &mut x { _ => 1 }"),
+            "(block => (match (&mut x) (_ => 1)))"
+        );
+        // A `*` at the start of a line starts a new statement.
+        assert_eq!(body("f()\n*r = 2"), "(block (call f); => (= (* r) 2))");
+    }
+
     #[test]
     fn enums() {
         assert_eq!(
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `references.fe` (also under tcc and the sanitizers), `reference_errors.fe`, `method_errors.fe`, and the new parser, sema, FIR pretty-printer and validator unit tests.

- [ ] **Step 5: Update the language documentation**

Add chapter 10 (ownership, with references only for now; moves, aliasing, boxes and drops are marked *planned*), rename the tool and errors chapters to 12 and 13, and update the lexical, expressions, structs and pattern-matching chapters, the errors chapter (E0302, E0310, E0219) and the README.

Modify `docs/language/01-lexical-structure.md`:

````diff
diff --git a/docs/language/01-lexical-structure.md b/docs/language/01-lexical-structure.md
index d03aca7..269a235 100644
--- a/docs/language/01-lexical-structure.md
+++ b/docs/language/01-lexical-structure.md
@@ -70,7 +70,7 @@ fn let var type struct enum impl match if else for in while loop
 break continue return true false self Self
 ```
 
-`for` and `in` are reserved now and will be used by planned features. `mut` is not a keyword: it only appears in `&mut self`.
+`for` and `in` are reserved now and will be used by planned features. `mut` is not a keyword: it only appears after `&`, in `&mut T`, `&mut x` and `&mut self`.
 
 ## Operators and punctuation
 
````

Modify `docs/language/03-expressions-and-operators.md`:

```diff
diff --git a/docs/language/03-expressions-and-operators.md b/docs/language/03-expressions-and-operators.md
index e13b273..5475797 100644
--- a/docs/language/03-expressions-and-operators.md
+++ b/docs/language/03-expressions-and-operators.md
@@ -16,11 +16,13 @@
 | 9 | `*` `/` `%` | numbers of the same type | same type |
 | prefix | `-` | a signed integer or a float | same type |
 | prefix | `!` | `bool` or an integer | logical not for `bool`, bitwise not for integers |
+| prefix | `&` `&mut` | a place (or any value, borrowed from a temporary) | `&T` / `&mut T`; see [chapter 10](10-ownership.md) |
+| prefix | `*` | `&T` or `&mut T` | the `T` it points to |
 | postfix | `f(args)`, `x.method(args)` | | a call; see [conversions](02-values-and-variables.md#no-implicit-conversions) for the `as_` methods |
 
-Using an operator on a type it doesn't support, such as `true + true` or `-x` with `x: u8`, is error E0219. Both sides of a binary operator must have the same type, except for the shift amount.
+Using an operator on a type it doesn't support, such as `true + true`, `-x` with `x: u8`, or `*x` with `x: int`, is error E0219. Operators don't look through references: compare `*a == *b`, not `a == b`. Both sides of a binary operator must have the same type, except for the shift amount.
 
-Binary operators group left to right: `10 - 4 - 3` is `(10 - 4) - 3`. Use parentheses to override precedence.
+Binary operators group left to right: `10 - 4 - 3` is `(10 - 4) - 3`. Use parentheses to override precedence. Prefix operators bind tighter than binary ones and looser than calls and field access: `*p.x` is `*(p.x)`, and `-*r * 2` is `(-(*r)) * 2`. `&&x` is `&(&x)`.
 
 Assignment is an expression of type `()`, so assignments don't chain: `a = b = 1` parses, but it is a type error (E0202), because `b = 1` has type `()`.
 
```

Modify `docs/language/07-structs-and-methods.md`:

```diff
diff --git a/docs/language/07-structs-and-methods.md b/docs/language/07-structs-and-methods.md
index d4123dc..75838d0 100644
--- a/docs/language/07-structs-and-methods.md
+++ b/docs/language/07-structs-and-methods.md
@@ -132,7 +132,7 @@ The first parameter decides what the method receives:
 | `&mut self` | a mutable reference to the value | yes, and the caller sees the change |
 | `self` | its own copy of the value | only its copy |
 
-You never write `&` at the call site: `c.bump()` borrows `c` automatically. Calling a `&mut self` method needs a value you're allowed to modify, so `c` must be a `var` (E0302 otherwise). Inside a method, `self.field` reads and writes go through the reference; assigning a field through `&self` is E0208, and calling a `&mut self` method from a `&self` method is E0302. A by-value `self`, like any parameter, is immutable and can't be declared with `var`; to change it, copy it into a variable first (`var s = self`), which is what the E0208 and E0302 hints suggest.
+You never write `&` at the call site: `c.bump()` borrows `c` automatically. Calling a `&mut self` method needs a value you're allowed to modify, so `c` must be a `var` (E0302 otherwise). Inside a method, `self.field` reads and writes go through the reference; assigning a field through `&self`, and calling a `&mut self` method from a `&self` method, are E0302. A by-value `self`, like any parameter, is immutable and can't be declared with `var`; to change it, copy it into a variable first (`var s = self`), which is what the E0208 and E0302 hints suggest. Functions can take references too; see [chapter 10](10-ownership.md).
 
 A method can be called on any expression of the right type, including a temporary: `Counter.new(2).get()`, or `Rect { w: 2.0, h: 0.25 }.area()`.
 
```

Modify `docs/language/09-pattern-matching.md`:

````diff
diff --git a/docs/language/09-pattern-matching.md b/docs/language/09-pattern-matching.md
index b3fee00..b9b234e 100644
--- a/docs/language/09-pattern-matching.md
+++ b/docs/language/09-pattern-matching.md
@@ -117,7 +117,7 @@ The left side of `let` is a pattern too, but it must match **every** possible va
 
 ## Matching through references
 
-When a pattern like `Circle(r)` meets a reference (for example `self` in a `&self` method), it looks through the reference to the value. Variables bound below that point copy fields that are scalars or tuples of scalars. Other fields (structs and enums) are bound as references of the same kind:
+When a pattern like `Circle(r)` meets a reference (for example `self` in a `&self` method, a `&T` parameter, or a scrutinee written `&x` or `&mut x`), it looks through the reference to the value. Variables bound below that point copy fields that are scalars or tuples of scalars. Other fields (structs and enums) are bound as references of the same kind:
 
 ```ferro
 impl Event {
@@ -130,6 +130,8 @@ impl Event {
 }
 ```
 
+Through `&mut`, the bindings can be used to change the matched value: after `match &mut ev { Click(at, _) => at.x = 0, _ => {} }`, `ev` holds the new `x`. See [chapter 10](10-ownership.md#matching-on-references).
+
 ## Exhaustiveness
 
 A `match` must cover every possible value of its scrutinee. If some value isn't matched by any arm, the program doesn't compile (E0401), and the error shows example values that are missing:
````

Create `docs/language/10-ownership.md`:

````markdown
# 10. Ownership and references

Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call or `match` that made it.

This chapter is being written together with the feature. References and borrowing work today. Moves, `.clone()`, the aliasing rules and drops are *planned* (Plan 3; see [below](#ownership-and-moves-planned)). Until moves arrive, every value is copied when it is assigned or passed.

## References

`&T` is a shared reference to a `T`, and `&mut T` is a mutable one. You create one with `&place` or `&mut place`, and read or write what it points to with `*`:

```ferro
fn swap(a: &mut int, b: &mut int) {
    let t = *a
    *a = *b
    *b = t
}

fn main() {
    var x = 1
    var y = 2
    swap(&mut x, &mut y)
    println("{} {}", x, y)     // 2 1
}
```

Through a `&mut` reference you can assign (`*r = v`) and use compound assignment (`*r += 1`). Through a `&` reference you can only read.

`&`, `&mut` and `*` are prefix operators, like `-` and `!`, so `*a + *b` adds the two values pointed to. Other operators don't look through references: write `*a == *b`, not `a == b` (E0219). Applying `*` to something that isn't a reference is E0219 as well.

### Automatic dereferencing

Field access and method calls go through references automatically, however many there are:

```ferro
type Point struct {
    x: int
    y: int
}

impl Point {
    fn shift(&mut self, d: int) {
        self.x += d
        self.y += d
    }
}

fn move_point(p: &mut Point, dx: int) {
    p.x += dx          // the same as (*p).x += dx
    p.shift(1)         // the method borrows *p again
}
```

A `&mut T` parameter can be passed on to another function that takes `&mut T`, and it can call both `&self` and `&mut self` methods. A `&T` can only call `&self` methods.

### Mutable borrows need a mutable place

`&mut place` needs a place you are allowed to modify: a `var` variable (or a part of one), or something reached through a `&mut` reference. Otherwise it is E0302:

```ferro
fn read_only(p: &Point, n: &mut int) {
    let x = 1
    bump(&mut x)       // error[E0302]: `x` is not declared as mutable
    bump(&mut p.x)     // error[E0302]: `p.x` is behind a `&` reference
    p.x = 5            // error[E0302]: cannot assign through a `&` reference
    *n = 5             // fine: `n` is `&mut int`
    bump(n)            // fine: passes the reference on
}
```

The parameter `n` itself can't be reassigned, because parameters are never `var`, but what it points to can be changed.

A value that isn't a place, such as `&5` or `&mut f()`, borrows a temporary that lives until the end of the call.

There is no automatic conversion from `&mut T` to `&T` for arguments yet. To pass a `&mut T` parameter `r` where `&T` is expected, write `&*r`.

### Printing references

`{}` and `{:?}` print what a reference points to, as in Rust: `println("{}", &x)` prints the value of `x`.

## Where references can be

References are limited to places where they can't outlive what they point to. A reference type can only be the **whole type of a parameter**. Writing `&` anywhere else in a type is E0310:

```ferro
fn first(l: &Line) -> &Point { ... }   // error[E0310]: a function can't return a reference
type Holder struct { p: &Point }       // error[E0310]: a field can't hold a reference
fn pair(t: (int, &int)) { ... }        // error[E0310]: a tuple can't hold a reference
fn deep(r: &&int) { ... }              // error[E0310]: a reference can't point to another reference
```

A `&` or `&mut` expression can only appear in two positions:

- as an argument of a call, including method calls and `print`/`println`/`eprintln`;
- as the value matched by `match`, `if let` or `while let`.

Anywhere else, such as `let r = &x`, `(1, &x)` or `(&x).method()`, it is E0310. A `let` or `var` variable can't hold a reference either, even one that came from a parameter (`let q = p`), and neither can a tuple.

Parameters and the variables bound by `match`, `if let` and `while let` patterns are the only variables that hold references.

## Matching on references

Matching on `&x` or `&mut x` looks at `x` without copying it. Variables bound in the pattern copy fields that are scalars (and tuples of them), and borrow other fields with a reference of the same kind:

```ferro
var s = Shape.Circle(Point { x: 1, y: 1 }, 2.5)
match &mut s {
    Circle(c, r) => c.x = 100     // `c` is `&mut Point`, `r` is a copied `f64`
    _ => {}
}
if let Circle(c, _) = &s {
    println("{}", c.x)            // 100
}
```

The same happens when the value matched is already a reference, such as a `&self` receiver or a `&T` parameter. See [Matching through references](09-pattern-matching.md#matching-through-references) in chapter 9.

## Ownership and moves (*planned*)

The rest of Plan 3 adds:

- **Moves.** Scalars, tuples of scalars and references are copied. Every other value (structs, enums, `Box`) *moves* when it is assigned, passed or returned, and using a variable after it has moved will be an error. `.clone()` will make an explicit copy.
- **Aliasing rules.** Within one call, a place borrowed with `&mut` can't be used by any other argument. While a `match` binding borrows a place, that place can't be changed.
- **`Box[T]`** for heap allocation and recursive types, with deterministic **drops** that free memory at the end of a scope.
````

Rename `docs/language/10-the-ferro-tool.md` to `docs/language/12-the-ferro-tool.md` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

````diff
diff --git a/docs/language/10-the-ferro-tool.md b/docs/language/12-the-ferro-tool.md
similarity index 98%
rename from docs/language/10-the-ferro-tool.md
rename to docs/language/12-the-ferro-tool.md
index 5ec596c..4beb5aa 100644
--- a/docs/language/10-the-ferro-tool.md
+++ b/docs/language/12-the-ferro-tool.md
@@ -1,4 +1,4 @@
-# 10. The `ferro` tool
+# 12. The `ferro` tool
 
 ```
 ferro <command> <file.fe> [options]
````

Rename `docs/language/11-errors.md` to `docs/language/13-errors.md` by applying this diff (`git apply` performs the rename; or `git mv` and edit by hand):

```diff
diff --git a/docs/language/11-errors.md b/docs/language/13-errors.md
similarity index 86%
rename from docs/language/11-errors.md
rename to docs/language/13-errors.md
index 09b1b31..9456f3c 100644
--- a/docs/language/11-errors.md
+++ b/docs/language/13-errors.md
@@ -1,4 +1,4 @@
-# 11. Error reference
+# 13. Error reference
 
 Every compiler error and warning has a code. Errors print in this format:
 
@@ -54,7 +54,7 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 | E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
 | E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
 | E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()` |
-| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true` or `-x` with `x: u8` |
+| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true`, `-x` with `x: u8`, or `*x` where `x` isn't a reference |
 | E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
 | E0223 | A struct literal or struct pattern that gives the same field twice |
 | E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
@@ -74,9 +74,10 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 
 | Code | Meaning |
 |---|---|
-| E0302 | Calling a `&mut self` method on something you may not modify: a `let` variable, or `self` inside a `&self` method |
+| E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method) |
+| E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |
 
-The other ownership errors arrive with Plan 3.
+The other ownership errors (moves and aliasing) arrive later in Plan 3.
 
 ## Patterns (E04xx)
 
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index d85e2fd..5657a85 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -38,8 +38,10 @@ $ ferro run fib.fe
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
 9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
-10. [The `ferro` tool](10-the-ferro-tool.md): `run`, `build`, `check`, and their flags
-11. [Error reference](11-errors.md): every compiler error code and what it means
+10. [Ownership and references](10-ownership.md): `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references
+11. Boxes (*planned*): `Box[T]`, recursive types, drops
+12. [The `ferro` tool](12-the-ferro-tool.md): `run`, `build`, `check`, and their flags
+13. [Error reference](13-errors.md): every compiler error code and what it means
 
 ## Status
 
@@ -56,7 +58,8 @@ $ ferro run fib.fe
 | Enums with data | Implemented |
 | `match`, `if let`, `while let`, all pattern forms | Implemented |
 | Exhaustiveness and unreachable-arm checking | Implemented |
-| Ownership, borrows (`&T`, `&mut T`), `Box` | Planned (Plan 3) |
+| References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references | Implemented |
+| Ownership: moves, `.clone()`, aliasing checks, `Box`, drops | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: references as values (&T/&mut T parameters, & and * expressions, auto-deref, E0310, E0302)"
```

---

### Task 2: Moves: `Operand::Move`, pattern consumption, `.clone()`, E0305–E0307, and `ferro_borrowck` with E0301

Non-Copy values now move (spec §2.6.1, §2.6.5), and a new crate checks that a moved value isn't used.

- **Consuming positions** move a non-Copy place: `let` initializers, assignment right sides, call and method arguments, a `self`-by-value receiver, `return`, block tails, `break` values, struct/tuple/variant fields, and the values of `if`/`match` branches. Lowering goes through one helper, `read(place, ty)`, which gives `Operand::Move` for non-Copy types and `Operand::Copy` otherwise. **Not consuming:** `print` arguments (read in place with `Copy`), `&`/`&mut` operands, field and deref bases, `&self`/`&mut self`/`.clone()` receivers, assignment targets and scrutinees.
- **Only whole locals move.** Sema's new `check_moves` pass (in `own.rs`) mirrors lowering's consuming positions and rejects every other move: E0305 for moving out through a reference (`*r`, `r.f`, `self.f` in a `&self` method, a by-value method called through a reference, a moving pattern on `*r`), E0306 for moving a field (`l.a`, `t.0`, `match pair.1`, `let Line { a, b } = pair.0`, and `g().0`). Hints suggest `.clone()`, taking the value apart with a pattern, or matching on `&x`.
- **Patterns consume.** An arm moves if its pattern binds a non-Copy value by value (`Tables::moving_binding`). Bindings are bitwise copies of the scrutinee's parts; once the arm is definitely taken (after its guard), lowering emits `Consume(scrutinee)`, which borrowck treats as a move and codegen ignores. Non-moving arms leave the scrutinee usable. `let` patterns now match a place initializer where it is, like a one-arm `match`, so `let P { x, y } = p` with Copy fields doesn't move `p`.
- **E0307:** a guard may not move a binding of its arm: if the guard fails, the bitwise copies are abandoned.
- **`.clone()`** exists on every type without a user `clone` method. It borrows its receiver (through references), returns `auto_deref(recv_ty)`, and lowers to `Rvalue::Clone(place)`. Codegen emits `ferro_clone_<ty>`, a bitwise copy until Task 4 adds boxes.
- **`ferro_borrowck` (new crate).** `init.rs` is a forward dataflow over FIR locals: each local is `maybe_init`/`maybe_uninit` with `moved_at: Option<Span>`. A whole-local assignment initializes; `Move`/`Consume` uninitialize and set `moved_at`; reads, borrows, clones and writes to projections are uses. `check.rs` reports a use while `moved_at` is set as **E0301** "use of moved value `x`", with a secondary "value moved here" label (", in an earlier iteration of the loop" when the move comes later in the source). Unreachable blocks report nothing.
- **Driver:** `check` now lowers and runs borrowck when sema found no errors; `Frontend` keeps the FIR, and validation becomes its own stage in `compile_to_c`.

**Files:**
- Modify: `Cargo.lock`
- Modify: `Cargo.toml`
- Create: `crates/ferro_borrowck/Cargo.toml`
- Create: `crates/ferro_borrowck/src/check.rs`
- Create: `crates/ferro_borrowck/src/init.rs`
- Create: `crates/ferro_borrowck/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_driver/Cargo.toml`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/lower/pat.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/own.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `docs/language/06-tuples.md`
- Modify: `docs/language/07-structs-and-methods.md`
- Modify: `docs/language/09-pattern-matching.md`
- Modify: `docs/language/10-ownership.md`
- Modify: `docs/language/13-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/move_errors.fe`
- Test: `tests/fail/move_out_errors.fe`
- Modify: `tests/run/empty_structs.fe`
- Test: `tests/run/moves.fe`
- Modify: `tests/run/receiver_order.fe`
- Modify: `tests/run/structs.fe`

**Interfaces:**
- Consumes: Task 1's references and `own.rs`; Plan 2's pattern lowering (`lower/pat.rs`) and `TyCtx::is_copy`.
- Produces:
  - FIR: `Operand::Move(Place)`, `StatementKind::Consume(Place)`, `Rvalue::Clone(Place)`, `Terminator::successors() -> Vec<BlockId>`. The validator requires `Move`/`Consume` of a whole local.
  - Lowering: `FnLowerer::{read(Place, Ty) -> Operand, print_operands(&[ExprId]) -> Vec<Operand>, push(StatementKind, Span)}`; `lower/pat.rs`: `consume_if_moving(PatId, &Place)` (replaced by `match_and_take` in Task 4).
  - Sema: `MethodRes::Clone`, `Tables::moving_binding(&Module, PatId) -> Option<PatId>`, `Checker::check_moves(&Block)` (called from `check_fn` after `check_ref_escapes`); `place_text` becomes `pub(crate)`.
  - `ferro_borrowck::check(&FirModule, &mut Diagnostics)`, and `ferro_borrowck::init::{Effect::{Use(Local), Move(Local), Init(Local)}, statement_effects(&Statement) -> Vec<Effect>, terminator_effects(&Terminator) -> Vec<Effect>, LocalInit { maybe_init, maybe_uninit, moved_at: Option<Span> }, InitState::{entry(&FirFn), local(Local) -> LocalInit, apply(Effect, Span)}, InitAnalysis::{compute(&FirFn), entry(BlockId) -> Option<&InitState>}, terminator_span(&Terminator) -> Span}`.
  - Codegen: `types::clone_value(&FirModule, &str, Ty) -> String`, generated `ferro_clone_<ty>` per compound type; `Move` is emitted like `Copy`, `Consume` emits nothing.
  - Driver: `Frontend.fir: FirModule`; stages `lower` and `borrowck` in `check`, `validate` in `compile_to_c`.
  - Error codes: E0301, E0305, E0306, E0307.

- [ ] **Step 1: Write the failing tests**

Add the run and fail programs below. E0301 comes from borrowck, which runs only on programs without sema errors, so it gets its own file (`move_errors.fe`) apart from E0305–E0307 (`move_out_errors.fe`). Three existing run programs reuse a struct after passing it by value or call a by-value method through `&mut self`; they now use `.clone()` (`empty_structs.fe`, `structs.fe`, `receiver_order.fe`, which still shows the receiver is evaluated before the arguments). The FIR pretty test `tuples_and_projections` changes in Step 3, because a `let` pattern now matches its place initializer without copying it into a temporary.

Create `tests/fail/move_errors.fe`:

```ferro
// E0301: using a value after it was moved. (Sema's move errors, E0305 to
// E0307, are in move_out_errors.fe: the borrow checker only runs on
// programs without them.)
type Point struct { x: int, y: int }
type Shape enum { Circle(c: Point), Empty }

impl Point {
    fn into_x(self) -> int { self.x }
}

fn take(p: Point) {}

fn after_move() {
    let p = Point { x: 1, y: 2 }
    let q = p
    println("{:?}", p) // error: E0301 @ 16
}

fn in_loop() {
    let p = Point { x: 1, y: 2 }
    var i = 0
    while i < 3 {
        take(p) // error: E0301 @ 23
        i += 1
    }
}

fn after_join(c: bool) {
    let p = Point { x: 1, y: 2 }
    if c {
        take(p)
    }
    take(p) // error: E0301 @ 33
}

fn after_match(s: Shape) {
    match s {
        Circle(c) => take(c)
        Empty => {}
    }
    match s {
        Empty => {} // error: E0301 @ 42
        _ => {}
    }
}

fn after_if_let(s: Shape) -> int {
    if let Circle(c) = s {
        take(c)
    }
    let t = s // error: E0301 @ 51
    0
}

fn after_self_by_value() -> int {
    let p = Point { x: 1, y: 2 }
    let x = p.into_x()
    x + p.y // error: E0301 @ 58
}

fn twice_in_one_call(p: Point) -> (Point, Point) {
    (p, p) // error: E0301 @ 62
}

fn main() {}
```

Create `tests/fail/move_out_errors.fe`:

```ferro
// Moving anything but a whole variable: out of a reference (E0305), out
// of a field (E0306), or of a match binding in its guard (E0307).
type Point struct { x: int, y: int }
type Line struct { a: Point, b: Point }
type Shape enum { Circle(c: Point), Empty }

impl Point {
    fn into_x(self) -> int { self.x }
}

impl Line {
    fn first(&self) -> Point {
        self.a // error: E0305 @ 13
    }
}

fn take(p: Point) {}
fn check(p: Point) -> bool { true }

fn through_refs(r: &Point, l: &Line, s: &Shape) {
    take(*r) // error: E0305 @ 21
    let a = l.a // error: E0305 @ 22
    let x = r.into_x() // error: E0305 @ 23
    match *s { // error: E0305 @ 24
        Circle(c) => take(c)
        Empty => {}
    }
    match s {
        Circle(c) => take(*c) // error: E0305 @ 29
        Empty => {}
    }
}

fn out_of_fields(l: Line, t: (Point, int), pair: (Line, Shape)) {
    take(l.a) // error: E0306 @ 35
    let p = t.0 // error: E0306 @ 36
    match pair.1 { // error: E0306 @ 37
        Circle(c) => take(c)
        Empty => {}
    }
    let Line { a, b } = pair.0 // error: E0306 @ 41
}

fn in_guards(s: Shape) {
    match s {
        Circle(c) if check(c) => {} // error: E0307 @ 46
        Circle(c) if c.x > 0 => take(c)
        _ => {}
    }
}

fn main() {}
```

Modify `tests/run/empty_structs.fe`:

```diff
diff --git a/tests/run/empty_structs.fe b/tests/run/empty_structs.fe
index 40349c8..5a881b4 100644
--- a/tests/run/empty_structs.fe
+++ b/tests/run/empty_structs.fe
@@ -12,10 +12,10 @@ fn never(n: N) -> int { match n {} }
 
 fn main() {
     let u = Unit {}
-    let t = (u, Unit.make())
+    let t = (u.clone(), Unit.make())
     let w = Wrap { u: Unit {}, n: 3 }
     println("{:?} {:?} {:?}", u, t, w)
-    println("{} {}", w.u.id(), w.n)
+    println("{} {}", w.u.clone().id(), w.n)
 }
 
 // expect:
```

Create `tests/run/moves.fe`:

```ferro
// Moves: structs, enums and non-Copy tuples move; scalars, references and
// tuples of them copy. `.clone()` makes a copy of anything.
type Point struct {
    x: int
    y: int
}

type Named struct {
    name: char
    at: Point
}

type Shape enum {
    Circle(center: Point, r: int)
    Seg(a: Point, b: Point)
    Empty
}

type State enum {
    Running(steps: Point)
    Done(total: int)
}

impl Point {
    fn new(x: int, y: int) -> Point {
        Point { x, y }
    }

    fn sum(&self) -> int {
        self.x + self.y
    }

    // Takes `self` by value: the receiver is moved into the call.
    fn into_pair(self) -> (int, int) {
        (self.x, self.y)
    }

    fn moved_by(self, d: int) -> Point {
        Point { x: self.x + d, y: self.y + d }
    }
}

fn show(p: Point) {
    println("show {:?}", p)
}

// Moves its parameter out again.
fn pass(p: Point) -> Point {
    p
}

fn make(n: int) -> Named {
    Named { name: 'n', at: Point.new(n, n) }
}

fn step(s: State) -> State {
    match s {
        Running(p) if p.x >= 3 => Done(p.sum())
        Running(p) => Running(p.moved_by(1))
        Done(t) => Done(t)
    }
}

fn area(s: &Shape) -> int {
    match s {
        Circle(_, r) => 3 * r * r
        Seg(a, b) => (b.x - a.x) * (b.y - a.y)
        Empty => 0
    }
}

fn main() {
    // Into and out of functions.
    let p = Point.new(1, 2)
    let q = pass(p)
    show(q)
    let n = make(5)
    let m = n
    println("{:?}", m)

    // A `var` can be given a new value after a move.
    var v = Point.new(3, 4)
    show(v)
    v = Point.new(5, 6)
    println("{:?}", v)
    var i = 0
    while i < 2 {
        let fresh = Point.new(i, i)
        v = fresh
        show(v)
        v = Point.new(-i, -i)
        i += 1
    }
    println("{:?}", v)
    // A move in a loop that is left right after it.
    let once = Point.new(4, 0)
    loop {
        show(once)
        break
    }
    // The receiver is moved before the arguments run, so `eo` can be
    // given a new value in them.
    var eo = Point.new(1, 1)
    let got = eo.moved_by({
        eo = Point.new(2, 2)
        10
    })
    println("{:?} {:?}", got, eo)

    // Moved on one path, used only on the other.
    let c = Point.new(7, 8)
    if v.x < 0 {
        show(c)
    } else {
        println("kept {:?}", c)
    }
    let d = Point.new(9, 9)
    if v.x > 0 {
        show(d)
        return
    }
    println("still have {:?}", d)

    // Arms that bind by value consume the scrutinee; others don't.
    let s = Shape.Circle(Point.new(1, 1), 2)
    match s {
        Circle(_, r) => println("radius {}", r)
        Seg(_, _) => println("segment")
        Empty => {}
    }
    println("{:?} {}", s, area(&s))
    let s2 = Shape.Seg(Point.new(0, 0), Point.new(2, 3))
    let first = match s2 {
        Seg(a, Point { x, .. }) => a.moved_by(x)
        Circle(c, _) => c
        Empty => Point.new(0, 0)
    }
    println("{:?}", first)

    // `if let` and `while let` that move.
    let e = Shape.Circle(Point.new(4, 4), 1)
    if let Circle(center, _) = e {
        show(center)
    }
    var st = State.Running(Point.new(0, 1))
    while let Running(p) = st {
        println("at {:?}", p)
        st = step(Running(p))
    }
    println("{:?}", st)
    println("{:?}", step(Running(Point.new(5, 5))))

    // Taking a tuple apart.
    let pair = (Point.new(1, 0), make(2))
    let (a, b) = pair
    println("{:?} {:?}", a, b.at)
    let nested = (1, (Point.new(2, 2), 'z'))
    let (k, (pt, ch)) = nested
    println("{} {:?} {}", k, pt.into_pair(), ch)

    // `.clone()` copies structs, enums and tuples, also through references.
    let orig = make(3)
    let copy = orig.clone()
    println("{:?} {:?}", orig, copy)
    let sh = Shape.Seg(Point.new(0, 0), Point.new(1, 1))
    let sh2 = sh.clone()
    show_shape(&sh)
    println("{:?}", sh2)
    let tup = (Point.new(6, 6), 1)
    let tup2 = tup.clone()
    let (tp, _) = tup
    println("{:?} {:?}", tp, tup2)
    println("{:?}", clone_of(&orig))
    match &orig {
        r => println("{}", r.at.clone().sum())
    }
    println("{}", 5.clone() + (1, 2).clone().1)

    // `self` by value.
    let w = Point.new(10, 20)
    println("{:?}", w.into_pair())
    println("{:?}", Point.new(1, 1).moved_by(2).into_pair())
}

fn show_shape(s: &Shape) {
    // `.clone()` through a reference copies the value it points to.
    let mine = s.clone()
    println("clone {:?} {}", mine, area(s))
}

fn clone_of(n: &Named) -> Named {
    n.clone()
}

// expect:
// show Point { x: 1, y: 2 }
// Named { name: 'n', at: Point { x: 5, y: 5 } }
// show Point { x: 3, y: 4 }
// Point { x: 5, y: 6 }
// show Point { x: 0, y: 0 }
// show Point { x: 1, y: 1 }
// Point { x: -1, y: -1 }
// show Point { x: 4, y: 0 }
// Point { x: 11, y: 11 } Point { x: 2, y: 2 }
// show Point { x: 7, y: 8 }
// still have Point { x: 9, y: 9 }
// radius 2
// Circle(Point { x: 1, y: 1 }, 2) 12
// Point { x: 2, y: 2 }
// show Point { x: 4, y: 4 }
// at Point { x: 0, y: 1 }
// at Point { x: 1, y: 2 }
// at Point { x: 2, y: 3 }
// at Point { x: 3, y: 4 }
// Done(7)
// Done(10)
// Point { x: 1, y: 0 } Point { x: 2, y: 2 }
// 1 (2, 2) z
// Named { name: 'n', at: Point { x: 3, y: 3 } } Named { name: 'n', at: Point { x: 3, y: 3 } }
// clone Seg(Point { x: 0, y: 0 }, Point { x: 1, y: 1 }) 1
// Seg(Point { x: 0, y: 0 }, Point { x: 1, y: 1 })
// Point { x: 6, y: 6 } (Point { x: 6, y: 6 }, 1)
// Named { name: 'n', at: Point { x: 3, y: 3 } }
// 6
// 7
// (10, 20)
// (3, 3)
```

Modify `tests/run/receiver_order.fe`:

```diff
diff --git a/tests/run/receiver_order.fe b/tests/run/receiver_order.fe
index 39a48fb..4e8c4e7 100644
--- a/tests/run/receiver_order.fe
+++ b/tests/run/receiver_order.fe
@@ -1,4 +1,5 @@
-// A by-value receiver is evaluated before the arguments, as in Rust.
+// A by-value receiver is evaluated before the arguments, as in Rust: the
+// copy made by `.clone()` is taken before `bump` runs.
 type P struct { n: int }
 
 impl P {
@@ -7,16 +8,16 @@ impl P {
         self.n += 1
         self.n
     }
-    fn go(&mut self) -> int { self.sum(self.bump()) }
+    fn go(&mut self) -> int { self.clone().sum(self.bump()) }
 }
 
 fn main() {
     var a = P { n: 10 }
     println("{}", a.go())
     var b = P { n: 10 }
-    println("{}", b.sum(b.bump()))
+    println("{}", b.clone().sum(b.bump()))
     var t = (P { n: 1 }, 0)
-    println("{}", t.0.sum(t.0.bump()))
+    println("{}", t.0.clone().sum(t.0.bump()))
     println("{} {} {}", a.n, b.n, t.0.n)
 }
 
```

Modify `tests/run/structs.fe`:

```diff
diff --git a/tests/run/structs.fe b/tests/run/structs.fe
index 1cf4a9c..6884bce 100644
--- a/tests/run/structs.fe
+++ b/tests/run/structs.fe
@@ -25,11 +25,11 @@ fn main() {
     println("{} {}", p.x, p.y)
     println("{:?}", p)
     var r = Rect { min: origin(), max: p, label: ('r', 1) }
-    println("{}", area(r))
+    println("{}", area(r.clone()))
     r.max.x = 10
     r.min.y -= 2
     println("{:?}", r)
-    println("{}", area(r))
+    println("{}", area(r.clone()))
     println("{:?}", Empty {})
     let sum = Point { x: r.max.x + r.min.x, y: r.max.y + r.min.y }
     println("{:?}", sum)
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `moves.fe` and the updated `empty_structs.fe`, `structs.fe` and `receiver_order.fe` fail to compile (E0225: no method named `clone`); `move_errors.fe` and `move_out_errors.fe` report `expected [...] got []`. All other tests pass.

- [ ] **Step 3: Implement**

Apply the changes below. The crate `crates/ferro_borrowck` is new; add it to the workspace `Cargo.toml` and to the driver's dependencies.

Modify `Cargo.lock`:

```diff
diff --git a/Cargo.lock b/Cargo.lock
index 1df6838..5a48eb0 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -2,6 +2,16 @@
 # It is not intended for manual editing.
 version = 4
 
+[[package]]
+name = "ferro_borrowck"
+version = "0.1.0"
+dependencies = [
+ "ferro_diag",
+ "ferro_fir",
+ "ferro_sema",
+ "ferro_syntax",
+]
+
 [[package]]
 name = "ferro_codegen_c"
 version = "0.1.0"
@@ -19,6 +29,7 @@ version = "0.1.0"
 name = "ferro_driver"
 version = "0.1.0"
 dependencies = [
+ "ferro_borrowck",
  "ferro_codegen_c",
  "ferro_diag",
  "ferro_fir",
```

Modify `Cargo.toml`:

```diff
diff --git a/Cargo.toml b/Cargo.toml
index 06b700e..d8e244b 100644
--- a/Cargo.toml
+++ b/Cargo.toml
@@ -12,6 +12,7 @@ ferro_diag = { path = "crates/ferro_diag" }
 ferro_syntax = { path = "crates/ferro_syntax" }
 ferro_sema = { path = "crates/ferro_sema" }
 ferro_fir = { path = "crates/ferro_fir" }
+ferro_borrowck = { path = "crates/ferro_borrowck" }
 ferro_codegen_c = { path = "crates/ferro_codegen_c" }
 ferro_runtime = { path = "crates/ferro_runtime" }
 ferro_driver = { path = "crates/ferro_driver" }
```

Create `crates/ferro_borrowck/Cargo.toml`:

```
[package]
name = "ferro_borrowck"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
ferro_diag.workspace = true
ferro_fir.workspace = true

[dev-dependencies]
ferro_syntax.workspace = true
ferro_sema.workspace = true
```

Create `crates/ferro_borrowck/src/check.rs`:

```rust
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
            "borrow it with `&{name}` instead of moving it, or move a copy: `{name}.clone()`"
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
```

Create `crates/ferro_borrowck/src/init.rs`:

```rust
//! Initialization dataflow over the locals of a FIR function.
//!
//! Every statement and terminator is described by its `Effect`s on whole
//! locals, in execution order. `InitAnalysis` runs them forward to a fixed
//! point and records the state at the entry of every block; a client
//! walks a block from that state with `InitState::apply` to get the state
//! at any statement.

use ferro_diag::Span;
use ferro_fir::*;

/// What one statement or terminator does to a local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The local, or a part of it, is read or borrowed, or a part of it is
    /// assigned. It must not have been moved.
    Use(Local),
    /// The whole local is moved (`Operand::Move` or `Consume`). It must
    /// not have been moved already.
    Move(Local),
    /// The whole local is assigned.
    Init(Local),
}

/// The effects of `s`, in order.
pub fn statement_effects(s: &Statement) -> Vec<Effect> {
    let mut out = vec![];
    match &s.kind {
        StatementKind::Assign(place, rv) => {
            rvalue_effects(rv, &mut out);
            out.push(write_effect(place));
        }
        StatementKind::Consume(place) => out.push(Effect::Move(place.local)),
    }
    out
}

/// The effects of `t`, in order. A call's destination is assigned when
/// the call returns, after its arguments are read.
pub fn terminator_effects(t: &Terminator) -> Vec<Effect> {
    let mut out = vec![];
    match t {
        Terminator::Branch { cond, .. } => operand_effect(cond, &mut out),
        Terminator::Call { args, dest, .. } => {
            for a in args {
                operand_effect(a, &mut out);
            }
            out.push(write_effect(dest));
        }
        Terminator::Goto(_) | Terminator::Return | Terminator::Unreachable => {}
    }
    out
}

/// A write to `place`: initializes a whole local, or uses the local whose
/// part it assigns.
fn write_effect(place: &Place) -> Effect {
    if place.proj.is_empty() {
        Effect::Init(place.local)
    } else {
        Effect::Use(place.local)
    }
}

fn operand_effect(op: &Operand, out: &mut Vec<Effect>) {
    match op {
        Operand::Copy(p) => out.push(Effect::Use(p.local)),
        Operand::Move(p) => out.push(Effect::Move(p.local)),
        Operand::Const(..) => {}
    }
}

fn rvalue_effects(rv: &Rvalue, out: &mut Vec<Effect>) {
    match rv {
        Rvalue::Use(a) | Rvalue::Unary(_, a) | Rvalue::Cast(a, _) => operand_effect(a, out),
        Rvalue::Binary(_, a, b) => {
            operand_effect(a, out);
            operand_effect(b, out);
        }
        Rvalue::Aggregate(_, ops) | Rvalue::Variant(_, _, ops) => {
            for op in ops {
                operand_effect(op, out);
            }
        }
        Rvalue::Ref(_, p) | Rvalue::Discriminant(p) | Rvalue::Clone(p) => {
            out.push(Effect::Use(p.local))
        }
    }
}

/// What is known about one local at a program point, over all paths that
/// reach it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalInit {
    /// On some path, the local holds a value.
    pub maybe_init: bool,
    /// On some path, the local holds no value: it was never assigned, or
    /// it was moved.
    pub maybe_uninit: bool,
    /// A move of the local that reaches this point without an assignment
    /// in between, on some path.
    pub moved_at: Option<Span>,
}

impl LocalInit {
    fn join(&mut self, other: LocalInit) -> bool {
        let old = *self;
        self.maybe_init |= other.maybe_init;
        self.maybe_uninit |= other.maybe_uninit;
        self.moved_at = self.moved_at.or(other.moved_at);
        *self != old
    }
}

/// The `LocalInit` of every local of a function, indexed by `Local`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitState {
    locals: Vec<LocalInit>,
}

impl InitState {
    /// The state at function entry: the parameters hold values and every
    /// other local (the return slot included) is uninitialized.
    pub fn entry(f: &FirFn) -> InitState {
        let locals = (0..f.locals.len())
            .map(|i| {
                let param = (1..=f.param_count).contains(&i);
                LocalInit {
                    maybe_init: param,
                    maybe_uninit: !param,
                    moved_at: None,
                }
            })
            .collect();
        InitState { locals }
    }

    pub fn local(&self, l: Local) -> LocalInit {
        self.locals[l.0 as usize]
    }

    /// Applies `effect`, which happens at `span`.
    pub fn apply(&mut self, effect: Effect, span: Span) {
        match effect {
            Effect::Use(_) => {}
            Effect::Move(l) => {
                self.locals[l.0 as usize] = LocalInit {
                    maybe_init: false,
                    maybe_uninit: true,
                    moved_at: Some(span),
                }
            }
            Effect::Init(l) => {
                self.locals[l.0 as usize] = LocalInit {
                    maybe_init: true,
                    maybe_uninit: false,
                    moved_at: None,
                }
            }
        }
    }

    /// Merges the state of another path into this one. Returns true if
    /// anything changed.
    fn join(&mut self, other: &InitState) -> bool {
        let mut changed = false;
        for (a, b) in self.locals.iter_mut().zip(&other.locals) {
            changed |= a.join(*b);
        }
        changed
    }
}

/// The span to blame for the effects of a terminator: the call for a call.
/// Other terminators only read Copy values, so they never report errors
/// or record moves.
pub fn terminator_span(t: &Terminator) -> Span {
    match t {
        Terminator::Call { span, .. } => *span,
        _ => Span::default(),
    }
}

/// The state at the entry of every block of a function.
#[derive(Debug)]
pub struct InitAnalysis {
    /// `None` for blocks that can't be reached.
    entry: Vec<Option<InitState>>,
}

impl InitAnalysis {
    pub fn compute(f: &FirFn) -> InitAnalysis {
        let mut entry: Vec<Option<InitState>> = vec![None; f.blocks.len()];
        entry[0] = Some(InitState::entry(f));
        let mut work = vec![BlockId(0)];
        while let Some(bb) = work.pop() {
            let block = &f.blocks[bb.0 as usize];
            let mut state = entry[bb.0 as usize]
                .clone()
                .expect("queued blocks are reached");
            for s in &block.stmts {
                for e in statement_effects(s) {
                    state.apply(e, s.span);
                }
            }
            let span = terminator_span(&block.term);
            for e in terminator_effects(&block.term) {
                state.apply(e, span);
            }
            for succ in block.term.successors() {
                let changed = match &mut entry[succ.0 as usize] {
                    Some(old) => old.join(&state),
                    slot @ None => {
                        *slot = Some(state.clone());
                        true
                    }
                };
                if changed && !work.contains(&succ) {
                    work.push(succ);
                }
            }
        }
        InitAnalysis { entry }
    }

    /// The state at the entry of `bb`, or `None` if no path reaches it.
    pub fn entry(&self, bb: BlockId) -> Option<&InitState> {
        self.entry[bb.0 as usize].as_ref()
    }
}
```

Create `crates/ferro_borrowck/src/lib.rs`:

```rust
//! Flow-sensitive ownership checks on FIR. Runs after lowering, and only
//! on programs that type-checked without errors.
//!
//! - `init`: which locals may be initialized, uninitialized or moved at
//!   each point of a function (a forward dataflow analysis).
//! - `check`: use of a moved value (E0301).
//!
//! The rules that need no dataflow (where references may go, what may be
//! moved at all) are checked earlier, by `ferro_sema`.

mod check;
pub mod init;

pub use check::check;
```

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 4fac318..c579703 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -7,7 +7,7 @@ use ferro_fir::*;
 
 mod types;
 
-use types::{c_type, field_name, int_c_type, variant_field_name, write_value};
+use types::{c_type, clone_value, field_name, int_c_type, variant_field_name, write_value};
 
 pub struct CodegenOptions {
     /// Panic on integer overflow (debug builds). When false, arithmetic wraps.
@@ -149,7 +149,8 @@ impl FnGen<'_> {
 
     fn operand(&self, op: &Operand) -> String {
         match op {
-            Operand::Copy(p) => self.place(p),
+            // A move is a bitwise copy; the source is never used again.
+            Operand::Copy(p) | Operand::Move(p) => self.place(p),
             Operand::Const(c, ty) => match (c, self.m.tcx.kind(*ty)) {
                 (Const::Int(v), TyKind::Int(it)) => int_const(*it, *v),
                 (Const::Float(v), TyKind::Float(ft)) => float_const(*ft, *v),
@@ -201,6 +202,10 @@ impl FnGen<'_> {
                 format!("(({}){{ {init} }})", c_type(self.m, *ty))
             }
             Rvalue::Discriminant(place) => format!("{}.tag", self.place(place)),
+            Rvalue::Clone(place) => {
+                let ty = self.f.place_ty(&self.m.tcx, place);
+                clone_value(self.m, &self.place(place), ty)
+            }
             Rvalue::Variant(ty, v, ops) => {
                 let c_ty = c_type(self.m, *ty);
                 if ops.is_empty() {
@@ -261,9 +266,14 @@ impl FnGen<'_> {
     }
 
     fn statement(&mut self, s: &Statement) {
-        let StatementKind::Assign(place, rv) = &s.kind;
-        let rhs = self.rvalue(rv, s.span);
-        let _ = writeln!(self.out, "    {} = {rhs};", self.place(place));
+        match &s.kind {
+            StatementKind::Assign(place, rv) => {
+                let rhs = self.rvalue(rv, s.span);
+                let _ = writeln!(self.out, "    {} = {rhs};", self.place(place));
+            }
+            // Only the borrow checker cares about consumed values.
+            StatementKind::Consume(_) => {}
+        }
     }
 
     fn terminator(&mut self, t: &Terminator) {
```

Modify `crates/ferro_codegen_c/src/types.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/types.rs b/crates/ferro_codegen_c/src/types.rs
index 0fa13ee..29b5d67 100644
--- a/crates/ferro_codegen_c/src/types.rs
+++ b/crates/ferro_codegen_c/src/types.rs
@@ -1,5 +1,6 @@
 //! C representations of Ferro types: type names, type definitions for
-//! compound types, and the generated `{:?}` printers.
+//! compound types, and the generated `{:?}` printers and `.clone()`
+//! functions.
 
 use std::collections::HashSet;
 use std::fmt::Write;
@@ -97,8 +98,22 @@ fn debug_fn(m: &FirModule, ty: Ty) -> String {
     format!("ferro_dbg_{}", c_type(m, ty))
 }
 
-/// Emits the C definitions of all compound types and their `{:?}`
-/// printers.
+/// The name of the generated `.clone()` function for a compound type.
+fn clone_fn(m: &FirModule, ty: Ty) -> String {
+    format!("ferro_clone_{}", c_type(m, ty))
+}
+
+/// A C expression for a clone of the lvalue `v` of type `ty`.
+pub(crate) fn clone_value(m: &FirModule, v: &str, ty: Ty) -> String {
+    if is_compound(m, ty) {
+        format!("{}(&{v})", clone_fn(m, ty))
+    } else {
+        v.to_string()
+    }
+}
+
+/// Emits the C definitions of all compound types, their `{:?}` printers
+/// and their `.clone()` functions.
 pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
     let order = compound_types_in_order(m);
     for &ty in &order {
@@ -130,6 +145,15 @@ pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
     for &ty in &order {
         emit_debug_fn(m, ty, out);
     }
+    for &ty in &order {
+        // No compound type owns memory yet, so a clone is a bitwise copy.
+        let name = c_type(m, ty);
+        let _ = writeln!(
+            out,
+            "static {name} {}(const {name} *p) {{\n    return *p;\n}}",
+            clone_fn(m, ty)
+        );
+    }
     if !order.is_empty() {
         out.push('\n');
     }
```

Modify `crates/ferro_driver/Cargo.toml`:

```diff
diff --git a/crates/ferro_driver/Cargo.toml b/crates/ferro_driver/Cargo.toml
index 8251f0c..ad4a11f 100644
--- a/crates/ferro_driver/Cargo.toml
+++ b/crates/ferro_driver/Cargo.toml
@@ -13,5 +13,6 @@ ferro_diag.workspace = true
 ferro_syntax.workspace = true
 ferro_sema.workspace = true
 ferro_fir.workspace = true
+ferro_borrowck.workspace = true
 ferro_codegen_c.workspace = true
 ferro_runtime.workspace = true
```

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index 97352f1..3eeda63 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -9,6 +9,7 @@ use std::time::{Duration, Instant};
 
 use ferro_codegen_c::CodegenOptions;
 use ferro_diag::{Diagnostic, Diagnostics, SourceFile};
+use ferro_fir::FirModule;
 use ferro_sema::Tables;
 use ferro_syntax::Interner;
 use ferro_syntax::ast::Module;
@@ -59,11 +60,14 @@ pub struct Frontend {
     pub module: Module,
     pub interner: Interner,
     pub tables: Tables,
-    /// Warnings from parsing and type checking (there were no errors).
+    /// The lowered program, which passed the borrow checker.
+    pub fir: FirModule,
+    /// Warnings from parsing and checking (there were no errors).
     pub warnings: Vec<Diagnostic>,
 }
 
-/// Parse and type-check. Returns all diagnostics, warnings included, if any
+/// Parse, type-check, lower to FIR and borrow-check: every check that can
+/// reject a program. Returns all diagnostics, warnings included, if any
 /// error was reported.
 pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<Diagnostic>> {
     let mut diags = Diagnostics::new();
@@ -79,10 +83,20 @@ pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<D
     if diags.has_errors() {
         return Err(diags.into_vec());
     }
+    let fir = stage("lower", timings, || {
+        ferro_fir::lower_module(&module, &tables, &interner)
+    });
+    stage("borrowck", timings, || {
+        ferro_borrowck::check(&fir, &mut diags)
+    });
+    if diags.has_errors() {
+        return Err(diags.into_vec());
+    }
     Ok(Frontend {
         module,
         interner,
         tables,
+        fir,
         warnings: diags.into_vec(),
     })
 }
@@ -100,18 +114,16 @@ pub fn compile_to_c(
     timings: &mut Timings,
 ) -> Result<Compiled, Vec<Diagnostic>> {
     let fe = check(file, timings)?;
-    let fir = stage("lower", timings, || {
-        let fir = ferro_fir::lower_module(&fe.module, &fe.tables, &fe.interner);
-        if cfg!(debug_assertions) {
+    if cfg!(debug_assertions) {
+        stage("validate", timings, || {
             // A panic here is reported as an internal compiler error.
-            if let Err(e) = ferro_fir::validate(&fir) {
+            if let Err(e) = ferro_fir::validate(&fe.fir) {
                 panic!("{e}");
             }
-        }
-        fir
-    });
+        });
+    }
     let c = stage("codegen", timings, || {
-        ferro_codegen_c::generate(&fir, file, &CodegenOptions { checked: !release })
+        ferro_codegen_c::generate(&fe.fir, file, &CodegenOptions { checked: !release })
     });
     Ok(Compiled {
         c,
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index 2eb7785..d250c0d 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -62,7 +62,13 @@ pub enum Const {
 
 #[derive(Clone, Debug, PartialEq)]
 pub enum Operand {
+    /// Reads the place, leaving it usable. For a value that isn't Copy
+    /// this is a bitwise read that doesn't take ownership (printing, and
+    /// pattern bindings before the arm consumes the scrutinee).
     Copy(Place),
+    /// Reads the place and takes ownership of the value: the place is
+    /// uninitialized afterwards. Always of a whole local (no projections).
+    Move(Place),
     Const(Const, Ty),
 }
 
@@ -95,6 +101,9 @@ pub enum Rvalue {
     Ref(bool, Place),
     /// The index of the variant an enum place holds, as a `u32`.
     Discriminant(Place),
+    /// A copy of the value at the place, made by `.clone()`. The place is
+    /// only read.
+    Clone(Place),
 }
 
 #[derive(Clone, Debug)]
@@ -107,6 +116,10 @@ pub struct Statement {
 #[derive(Clone, Debug)]
 pub enum StatementKind {
     Assign(Place, Rvalue),
+    /// The value of a whole local is used up by a pattern whose bindings
+    /// took it apart (a moving `match` arm, `if let`, `while let` or
+    /// `let`). It counts as a move; it generates no code.
+    Consume(Place),
 }
 
 #[derive(Clone, Debug)]
@@ -143,6 +156,20 @@ pub enum Terminator {
     Unreachable,
 }
 
+impl Terminator {
+    /// The blocks control may go to next.
+    pub fn successors(&self) -> Vec<BlockId> {
+        match self {
+            Terminator::Goto(t) => vec![*t],
+            Terminator::Branch {
+                then_bb, else_bb, ..
+            } => vec![*then_bb, *else_bb],
+            Terminator::Call { target, .. } => target.iter().copied().collect(),
+            Terminator::Return | Terminator::Unreachable => vec![],
+        }
+    }
+}
+
 #[derive(Clone, Debug)]
 pub struct BasicBlock {
     pub stmts: Vec<Statement>,
@@ -185,7 +212,7 @@ impl FirFn {
 
     pub fn operand_ty(&self, tcx: &TyCtx, op: &Operand) -> Ty {
         match op {
-            Operand::Copy(p) => self.place_ty(tcx, p),
+            Operand::Copy(p) | Operand::Move(p) => self.place_ty(tcx, p),
             Operand::Const(_, ty) => *ty,
         }
     }
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 84d8729..ad847f9 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -5,6 +5,12 @@
 //! `break`, `continue`, `panic`) lowering continues in a fresh block that has
 //! no predecessors; such dead blocks end in `Unreachable` unless code after
 //! them adds a terminator.
+//!
+//! Reading a place in a *consuming* position (a `let` initializer, an
+//! assignment's right side, a call argument, ...) moves it if its type
+//! isn't Copy (`Operand::Move`); sema has checked that such a place is a
+//! whole variable. `print` arguments, `&` operands, field bases, `&self`
+//! receivers and scrutinees are read without moving.
 
 use std::collections::HashMap;
 
@@ -119,14 +125,15 @@ impl<'a> FnLowerer<'a> {
         BlockId(self.blocks.len() as u32 - 1)
     }
 
-    fn assign(&mut self, place: &Place, rvalue: Rvalue, span: Span) {
-        let stmt = Statement {
-            kind: StatementKind::Assign(place.clone(), rvalue),
-            span,
-        };
+    fn push(&mut self, kind: StatementKind, span: Span) {
+        let stmt = Statement { kind, span };
         self.blocks[self.cur.0 as usize].stmts.push(stmt);
     }
 
+    fn assign(&mut self, place: &Place, rvalue: Rvalue, span: Span) {
+        self.push(StatementKind::Assign(place.clone(), rvalue), span);
+    }
+
     fn assign_unit(&mut self, place: &Place, span: Span) {
         self.assign(place, Rvalue::Use(Operand::unit()), span);
     }
@@ -244,8 +251,19 @@ impl<'a> FnLowerer<'a> {
         tmp
     }
 
-    /// Lowers `e` to an operand. Literals become constants and places are
-    /// read in place; everything else is computed into a temporary.
+    /// Reads all of `place`, of type `ty`, in a consuming position: a copy
+    /// for Copy types, a move otherwise.
+    fn read(&self, place: Place, ty: Ty) -> Operand {
+        if self.t.tcx.is_copy(ty) {
+            Operand::Copy(place)
+        } else {
+            Operand::Move(place)
+        }
+    }
+
+    /// Lowers `e`, which is in a consuming position, to an operand.
+    /// Literals become constants and places are read in place; everything
+    /// else is computed into a temporary.
     fn operand(&mut self, e: ExprId) -> Operand {
         let ty = self.t.ty(e);
         match &self.m.expr(e).kind {
@@ -260,7 +278,10 @@ impl<'a> FnLowerer<'a> {
                 ExprKind::Float(v) => Operand::Const(Const::Float(-v), ty),
                 _ => Operand::Copy(self.temp_of(e)),
             },
-            _ => Operand::Copy(self.place_of(e)),
+            _ => {
+                let place = self.place_of(e);
+                self.read(place, ty)
+            }
         }
     }
 
@@ -268,10 +289,12 @@ impl<'a> FnLowerer<'a> {
     /// fixed before later operands are evaluated (`x + { x = 5; 1 }`).
     fn stable_operand(&mut self, e: ExprId) -> Operand {
         if self.is_place_expr(e) {
+            let ty = self.t.ty(e);
             let place = self.place_of(e);
-            let tmp = self.temp(self.t.ty(e));
-            self.assign(&tmp, Rvalue::Use(Operand::Copy(place)), self.m.expr(e).span);
-            return Operand::Copy(tmp);
+            let tmp = self.temp(ty);
+            let value = self.read(place, ty);
+            self.assign(&tmp, Rvalue::Use(value), self.m.expr(e).span);
+            return self.read(tmp, ty);
         }
         self.operand(e)
     }
@@ -291,6 +314,25 @@ impl<'a> FnLowerer<'a> {
             .collect()
     }
 
+    /// The arguments of `print`/`println`/`eprintln`, left to right. They
+    /// are only borrowed: Copy values are read as for `operands`, and other
+    /// values are read where they are, without moving.
+    fn print_operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
+        let n = es.len();
+        es.iter()
+            .enumerate()
+            .map(|(i, &e)| {
+                if !self.t.tcx.is_copy(self.t.ty(e)) {
+                    Operand::Copy(self.place_of(e))
+                } else if i + 1 < n {
+                    self.stable_operand(e)
+                } else {
+                    self.operand(e)
+                }
+            })
+            .collect()
+    }
+
     // ----- expressions ---------------------------------------------------
 
     fn lower_into(&mut self, dest: &Place, e: ExprId) {
@@ -362,6 +404,10 @@ impl<'a> FnLowerer<'a> {
                     let ops = self.operands(args);
                     self.call_fn(dest, id, ops, span);
                 }
+                MethodRes::Clone => {
+                    let place = self.deref_place_of(*recv);
+                    self.assign(dest, Rvalue::Clone(place), span);
+                }
             },
             ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
             ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
@@ -540,14 +586,9 @@ impl<'a> FnLowerer<'a> {
                 self.assign(&tmp, Rvalue::Ref(wanted_mut, place), span);
                 Operand::Copy(tmp)
             }
-            // A value receiver is read before the arguments are evaluated,
-            // so copy it into a temporary (`b.sum(b.bump())`).
-            ReceiverKind::Value if self.t.tcx.pointee(recv_ty).is_some() => {
-                let place = self.deref_place_of(recv);
-                let tmp = self.temp(param_ty);
-                self.assign(&tmp, Rvalue::Use(Operand::Copy(place)), span);
-                Operand::Copy(tmp)
-            }
+            // A value receiver is moved before the arguments are evaluated
+            // (`b.sum(b.bump())`). It is never a reference: sema rejects
+            // moving out of one (E0305).
             ReceiverKind::Value => self.stable_operand(recv),
         }
     }
@@ -592,7 +633,7 @@ impl<'a> FnLowerer<'a> {
                     newline: b != Builtin::Print,
                     stderr: b == Builtin::Eprintln,
                 };
-                (callee, self.operands(&args[1..]))
+                (callee, self.print_operands(&args[1..]))
             }
             Res::Local(_) => unreachable!("calling a local is rejected by type checking"),
         };
```

Modify `crates/ferro_fir/src/lower/pat.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower/pat.rs b/crates/ferro_fir/src/lower/pat.rs
index 379128f..494b526 100644
--- a/crates/ferro_fir/src/lower/pat.rs
+++ b/crates/ferro_fir/src/lower/pat.rs
@@ -4,6 +4,11 @@
 //! A pattern is lowered to a chain of tests on the matched place. Each
 //! test branches to a `fail` block on mismatch; bindings are assigned as
 //! the tests pass. Arms are tried in order.
+//!
+//! Bindings are assigned bitwise (`Operand::Copy` of the matched part),
+//! even for values that aren't Copy. If a pattern binds such a value, the
+//! arm takes the scrutinee apart: once the arm is definitely taken (after
+//! its guard), a `Consume` of the scrutinee marks it as moved.
 
 use ferro_sema::LocalId;
 use ferro_syntax::ast::{self, Arm, ExprId, PatId, PatKind, PatLit};
@@ -25,10 +30,25 @@ impl<'a> FnLowerer<'a> {
             self.lower_into(&local, init);
             return;
         }
-        let tmp = self.temp(self.t.ty(init));
-        self.lower_into(&tmp, init);
+        // Like a one-arm `match`: a place is matched where it is.
+        let place = self.place_of(init);
         // The pattern is irrefutable, so it needs no tests.
-        self.match_pat(pat, tmp, None);
+        self.match_pat(pat, place.clone(), None);
+        self.consume_if_moving(pat, &place);
+    }
+
+    /// Emits `Consume(place)` if `pat`, which has just matched the
+    /// scrutinee `place`, moved parts of it into bindings.
+    fn consume_if_moving(&mut self, pat: PatId, place: &Place) {
+        if self.t.moving_binding(self.m, pat).is_none() {
+            return;
+        }
+        assert!(
+            place.proj.is_empty(),
+            "sema allows moving patterns only on whole variables"
+        );
+        let span = self.m.pat(pat).span;
+        self.push(StatementKind::Consume(place.clone()), span);
     }
 
     pub(super) fn lower_match(&mut self, dest: &Place, scrut: ExprId, arms: &[Arm]) {
@@ -54,6 +74,7 @@ impl<'a> FnLowerer<'a> {
                     self.switch_to(body_bb);
                 }
             }
+            self.consume_if_moving(arm.pat, &place);
             self.lower_into(dest, arm.body);
             self.goto(join);
             self.switch_to(next);
@@ -75,7 +96,8 @@ impl<'a> FnLowerer<'a> {
         let place = self.place_of(scrut);
         let else_bb = self.new_block();
         let join = self.new_block();
-        self.match_pat(pat, place, Some(else_bb));
+        self.match_pat(pat, place.clone(), Some(else_bb));
+        self.consume_if_moving(pat, &place);
         self.lower_block_into(dest, then);
         self.goto(join);
         self.switch_to(else_bb);
@@ -100,7 +122,8 @@ impl<'a> FnLowerer<'a> {
         self.goto(head);
         self.switch_to(head);
         let place = self.place_of(scrut);
-        self.match_pat(pat, place, Some(exit));
+        self.match_pat(pat, place.clone(), Some(exit));
+        self.consume_if_moving(pat, &place);
         self.loops.push(super::LoopFrame {
             break_bb: exit,
             continue_bb: head,
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index 2c69c70..aaed022 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -24,6 +24,7 @@ pub fn place(p: &Place) -> String {
 fn operand(op: &Operand) -> String {
     match op {
         Operand::Copy(p) => place(p),
+        Operand::Move(p) => format!("move {}", place(p)),
         Operand::Const(c, _) => match c {
             Const::Int(v) => v.to_string(),
             Const::Float(v) => format!("{v:?}"),
@@ -56,6 +57,7 @@ fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
             format!("{name}({})", ops.join(", "))
         }
         Rvalue::Discriminant(p) => format!("discriminant({})", place(p)),
+        Rvalue::Clone(p) => format!("clone({})", place(p)),
         Rvalue::Use(op) => operand(op),
         Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
         Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
@@ -85,8 +87,12 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
     for (i, bb) in f.blocks.iter().enumerate() {
         let _ = writeln!(out, "  bb{i}:");
         for s in &bb.stmts {
-            let StatementKind::Assign(p, rv) = &s.kind;
-            let _ = writeln!(out, "    {} = {}", place(p), rvalue(m, rv));
+            let _ = match &s.kind {
+                StatementKind::Assign(p, rv) => {
+                    writeln!(out, "    {} = {}", place(p), rvalue(m, rv))
+                }
+                StatementKind::Consume(p) => writeln!(out, "    consume {}", place(p)),
+            };
         }
         let term = match &bb.term {
             Terminator::Goto(t) => format!("goto bb{}", t.0),
@@ -333,15 +339,13 @@ fn main() -> () {
     let _1: (i64, (bool, f64)) // t
     let _2: (bool, f64)
     let _3: ()
-    let _4: (i64, (bool, f64))
-    let _5: i64 // a
+    let _4: i64 // a
   bb0:
     _2 = (bool, f64) { true, 2.5 }
     _1 = (i64, (bool, f64)) { 1, _2 }
     _1.1.1 = 0.5
     _3 = ()
-    _4 = _1
-    _5 = _4.0
+    _4 = _1.0
     _0 = ()
     return
 }
@@ -465,6 +469,55 @@ fn main() -> () {
         assert_eq!(pretty_fn(&m, &m.fns[3]), expected);
     }
 
+    #[test]
+    fn moves_consumes_and_clones() {
+        let src = "type P struct { x: int }
+fn take(p: P) {}
+fn f(p: P, o: (P, int)) -> P {
+    println(\"{:?}\", p)
+    let q = p.clone()
+    take(p)
+    match o {
+        (a, 1) => a
+        _ => q
+    }
+}
+fn main() {}";
+        // Printing and `.clone()` only read `p`; the binding `a` is a
+        // bitwise copy, and the arm that made it consumes `o`.
+        let m = lower(src);
+        let expected = "\
+fn f(_1: P, _2: (P, i64)) -> P {
+    let _3: ()
+    let _4: P // q
+    let _5: ()
+    let _6: P // a
+    let _7: bool
+  bb0:
+    _3 = println[1 pieces](_1) -> bb1
+  bb1:
+    _4 = clone(_1)
+    _5 = take(move _1) -> bb2
+  bb2:
+    _6 = _2.0
+    _7 = _2.1 == 1
+    branch _7 -> bb5, bb4
+  bb3:
+    return
+  bb4:
+    _0 = move _4
+    goto bb3
+  bb5:
+    consume _2
+    _0 = move _6
+    goto bb3
+  bb6:
+    unreachable
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
+    }
+
     #[test]
     fn loop_with_break_value() {
         let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index 378be17..d566bef 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -70,10 +70,27 @@ impl Validator<'_> {
     fn operand_ty(&self, op: &Operand) -> Result<Ty, String> {
         match op {
             Operand::Copy(p) => self.place_ty(p),
+            Operand::Move(p) => {
+                self.whole_local("move", p)?;
+                self.place_ty(p)
+            }
             Operand::Const(_, ty) => Ok(*ty),
         }
     }
 
+    /// Moves and consumes take a whole local: sema rejects moving out of a
+    /// field or through a reference.
+    fn whole_local(&self, what: &str, p: &Place) -> Result<(), String> {
+        if p.proj.is_empty() {
+            Ok(())
+        } else {
+            Err(format!(
+                "{what} of `{}`, which is not a whole local",
+                crate::pretty::place(p)
+            ))
+        }
+    }
+
     fn block(&self, b: BlockId) -> Result<(), String> {
         if (b.0 as usize) < self.f.blocks.len() {
             Ok(())
@@ -137,6 +154,7 @@ impl Validator<'_> {
                 }
                 Ok(*ty)
             }
+            Rvalue::Clone(place) => self.place_ty(place),
             Rvalue::Discriminant(place) => {
                 let ty = self.place_ty(place)?;
                 match self.m.tcx.adt_of(ty) {
@@ -190,7 +208,13 @@ impl Validator<'_> {
     }
 
     fn statement(&self, s: &Statement) -> Result<(), String> {
-        let StatementKind::Assign(place, rv) = &s.kind;
+        let (place, rv) = match &s.kind {
+            StatementKind::Assign(place, rv) => (place, rv),
+            StatementKind::Consume(place) => {
+                self.whole_local("consume", place)?;
+                return self.place_ty(place).map(|_| ());
+            }
+        };
         let place_ty = self.place_ty(place)?;
         let rv_ty = self.rvalue_ty(rv)?;
         if place_ty == Ty::NEVER {
@@ -370,6 +394,39 @@ mod tests {
         );
     }
 
+    #[test]
+    fn moves_take_whole_locals() {
+        // `_2: (i64, i64)`, moved whole: fine.
+        let mut m = module(unit_fn(vec![], Terminator::Return));
+        let pair = m.tcx.intern(TyKind::Tuple(vec![Ty::I64, Ty::I64]));
+        m.fns[0].locals.push(LocalDecl {
+            ty: pair,
+            name: None,
+        });
+        let whole = Place::local(Local(2));
+        let part = whole.project(Proj::Field(0));
+        let consume = |p: &Place| Statement {
+            kind: StatementKind::Consume(p.clone()),
+            span: Span::new(0, 0),
+        };
+        m.fns[0].blocks[0].stmts = vec![
+            assign(1, Rvalue::Clone(part.clone())),
+            assign(2, Rvalue::Use(Operand::Move(whole.clone()))),
+            consume(&whole),
+        ];
+        assert_eq!(validate(&m), Ok(()));
+        m.fns[0].blocks[0].stmts = vec![assign(1, Rvalue::Use(Operand::Move(part.clone())))];
+        assert_eq!(
+            validate(&m),
+            Err("invalid FIR in `main`: bb0: move of `_2.0`, which is not a whole local".into())
+        );
+        m.fns[0].blocks[0].stmts = vec![consume(&part)];
+        assert_eq!(
+            validate(&m),
+            Err("invalid FIR in `main`: bb0: consume of `_2.0`, which is not a whole local".into())
+        );
+    }
+
     #[test]
     fn checks_references() {
         // `_2: &mut i64`; `_2 = &mut _1` then `*_2 = 5` is fine.
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index a481e4e..2f154fd 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -481,6 +481,7 @@ impl Checker<'_> {
         let span = f.body.tail.map(|t| self.span(t)).unwrap_or(f.body.span);
         self.coerce(body_ty, info.sig.ret, span);
         self.check_ref_escapes(&f.body);
+        self.check_moves(&f.body);
     }
 
     // ----- helpers -------------------------------------------------------
@@ -1064,6 +1065,79 @@ type L struct { a: P, b: P }
         assert_eq!(body_codes("let x = 1\n x = 2"), ["E0208"]);
     }
 
+    #[test]
+    fn moves_of_whole_variables_only() {
+        // Whole variables move anywhere; scalars and references copy.
+        assert_eq!(
+            with_point(
+                "fn take(l: L) {}\nfn f(p: P, l: L, r: &P) -> P { let (a, b) = (l, 1)\n take(a)\n let q = r.x\n match p { m => m } }"
+            ),
+            Vec::<&str>::new()
+        );
+        // E0305: out of a reference.
+        assert_eq!(with_point("fn f(r: &P) -> P { *r }"), ["E0305"]);
+        assert_eq!(with_point("fn f(l: &mut L) -> P { l.a }"), ["E0305"]);
+        assert_eq!(
+            with_point("fn f(r: &P) { match *r { q => {} } }"),
+            ["E0305"]
+        );
+        assert_eq!(
+            codes(
+                "type C struct {}\nimpl C {\n fn eat(self) {}\n fn f(&self) { self.eat() }\n}\nfn main() {}"
+            ),
+            ["E0305"]
+        );
+        // E0306: out of a field.
+        assert_eq!(with_point("fn f(l: L) -> P { l.b }"), ["E0306"]);
+        assert_eq!(
+            with_point("fn g() -> (P, int) { (P { x: 1, y: 2 }, 3) }\nfn f() -> P { g().0 }"),
+            ["E0306"]
+        );
+        assert_eq!(
+            with_point("fn f(t: (L, int)) { let L { a, b } = t.0 }"),
+            ["E0306"]
+        );
+        assert_eq!(
+            with_point("fn f(l: L) -> int { let P { x, y } = l.a\n x + y }"),
+            Vec::<&str>::new(),
+            "binding only Copy fields doesn't move"
+        );
+        assert_eq!(
+            with_point("fn f(t: (P, int)) { match t.0 { q => {} } }"),
+            ["E0306"]
+        );
+        // Not moves: borrows, printing, field reads, `.clone()`.
+        assert_eq!(
+            with_point(
+                "fn g(p: &P) {}\nfn f(l: L) -> P { g(&l.a)\n println(\"{:?}\", l.b)\n let _ = l.a.x\n l.a.clone() }"
+            ),
+            Vec::<&str>::new()
+        );
+        // E0307: a guard moves a binding of its arm.
+        assert_eq!(
+            with_point(
+                "fn take(p: P) -> bool { true }\nfn f(o: (P, int)) { match o { (p, _) if take(p) => {}\n _ => {} } }"
+            ),
+            ["E0307"]
+        );
+        assert_eq!(
+            with_point("fn f(o: (P, int)) { match o { (p, _) if p.x > 0 => {}\n _ => {} } }"),
+            Vec::<&str>::new()
+        );
+    }
+
+    #[test]
+    fn clone_works_on_every_type() {
+        ok(
+            "type P struct { x: int }\nfn f(p: &P, t: (P, bool)) -> (P, int, (P, bool)) { (p.clone(), 1.clone(), t.clone()) }\nfn main() {}",
+        );
+        assert_eq!(body_codes("let _ = 1.clone(2)"), ["E0203"]);
+        // A type's own `clone` method wins.
+        ok(
+            "type P struct { x: int }\nimpl P {\n fn clone(&self) -> int { self.x }\n}\nfn main() { let n: int = P { x: 1 }.clone() }",
+        );
+    }
+
     #[test]
     fn impl_errors() {
         assert_eq!(codes("impl Nope {}\nfn main() {}"), ["E0204"]);
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index 5bca81f..c249f95 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -444,7 +444,7 @@ impl Checker<'_> {
 
     /// A short description of a place for messages: `p`, `self.x`, `t.0`,
     /// `*r`.
-    fn place_text(&self, e: ExprId) -> String {
+    pub(crate) fn place_text(&self, e: ExprId) -> String {
         match &self.m.expr(e).kind {
             ExprKind::Name(sym) => self.name(*sym).to_string(),
             ExprKind::Field(base, name) => {
@@ -978,6 +978,11 @@ impl Checker<'_> {
             self.t.method.insert(e, MethodRes::Method(id));
             return info.sig.ret;
         }
+        if method == "clone" {
+            self.check_call_args(e, "method `clone`", &[], args);
+            self.t.method.insert(e, MethodRes::Clone);
+            return self_ty;
+        }
         if let Some(target) = method
             .strip_prefix("as_")
             .and_then(crate::check::primitive_type)
```

Modify `crates/ferro_sema/src/own.rs`:

```diff
diff --git a/crates/ferro_sema/src/own.rs b/crates/ferro_sema/src/own.rs
index d5a0a7f..691cb8a 100644
--- a/crates/ferro_sema/src/own.rs
+++ b/crates/ferro_sema/src/own.rs
@@ -1,13 +1,18 @@
-//! Ownership rules that need only the AST and its types: where references
-//! may appear (E0310). References live only in parameters and in the
-//! bindings of `match`, `if let` and `while let`, so no reference outlives
-//! the call or match it was made for, and no lifetimes are needed.
+//! Ownership rules that need only the AST and its types:
+//!
+//! - where references may appear (E0310). References live only in
+//!   parameters and in the bindings of `match`, `if let` and `while let`,
+//!   so no reference outlives the call or match it was made for, and no
+//!   lifetimes are needed;
+//! - what may be moved (E0305, E0306, E0307). Only whole variables are
+//!   moved, so the flow-sensitive check in `ferro_borrowck` (E0301) only
+//!   has to track whole variables.
 
 use ferro_diag::Diagnostic;
 use ferro_syntax::ast::*;
 
 use crate::check::Checker;
-use crate::{Builtin, MethodRes, Res, Ty};
+use crate::{Builtin, LocalId, MethodRes, Res, Ty};
 
 /// Where a type is written, for the E0310 checks.
 #[derive(Clone, Copy, PartialEq, Eq)]
@@ -235,3 +240,320 @@ impl Checker<'_> {
             .fold(false, |r, s| self.ref_bindings(s) | r)
     }
 }
+
+impl Checker<'_> {
+    /// Reports moves of anything but a whole variable: out of a reference
+    /// (E0305), out of a field (E0306), and of a match binding inside its
+    /// arm's guard (E0307).
+    pub(crate) fn check_moves(&mut self, body: &Block) {
+        MoveCheck {
+            cx: self,
+            guard: vec![],
+        }
+        .block(body);
+    }
+}
+
+/// Walks a function body and checks every expression in a *consuming*
+/// position: one whose value is moved if it isn't Copy. That's every
+/// position except `&` operands, field bases, `&self` receivers,
+/// `.clone()` receivers, `print` arguments, assignment targets and
+/// scrutinees (which move only if a pattern binds by value).
+struct MoveCheck<'c, 'a> {
+    cx: &'c mut Checker<'a>,
+    /// The bindings of the arms whose guards are being checked.
+    guard: Vec<LocalId>,
+}
+
+impl MoveCheck<'_, '_> {
+    fn block(&mut self, b: &Block) {
+        for stmt in &b.stmts {
+            match stmt {
+                Stmt::Let { pat, init, .. } => {
+                    if matches!(self.cx.m.pat(*pat).kind, PatKind::Binding(_))
+                        && self.cx.t.pat_local.contains_key(pat)
+                    {
+                        self.consumed(*init);
+                    } else {
+                        // `let (a, b) = pair` takes `pair` apart like a
+                        // one-arm `match`.
+                        self.scrutinee(*init, &[*pat], true);
+                    }
+                }
+                Stmt::Expr(e) => self.consumed(*e),
+            }
+        }
+        if let Some(tail) = b.tail {
+            self.consumed(tail);
+        }
+    }
+
+    /// `e` is in a consuming position.
+    fn consumed(&mut self, e: ExprId) {
+        let ty = self.cx.t.ty(e);
+        if !self.cx.t.tcx.is_copy(ty) {
+            self.move_out(e, None, false);
+        }
+        self.visit(e);
+    }
+
+    /// Checks a move of the value of `e`, which isn't Copy. For a
+    /// scrutinee, `binding` is the pattern binding that moves it, and
+    /// `is_let` says whether the pattern is a `let`'s.
+    fn move_out(&mut self, e: ExprId, binding: Option<PatId>, is_let: bool) {
+        // Matching on a reference binds references, but a `let` can't
+        // hold one.
+        let suggest_ref_match = binding.is_some() && !is_let;
+        if self.cx.t.variant.contains_key(&e) {
+            return;
+        }
+        let span = self.cx.span(e);
+        let text = self.cx.place_text(e);
+        let ty = self.cx.ty_name(self.cx.t.ty(e));
+        let d = match &self.cx.m.expr(e).kind {
+            ExprKind::Name(_) => match self.cx.t.res.get(&e) {
+                Some(Res::Local(l)) if self.guard.contains(l) => {
+                    Diagnostic::error("E0307", format!("cannot move `{text}` in a match guard"))
+                        .primary(span, format!("moves `{text}`, a `{ty}`"))
+                        .note("if the guard fails, the value is still needed by the arms after it")
+                        .hint(format!("borrow it instead: pass `&{text}`"))
+                }
+                _ => return,
+            },
+            ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) | ExprKind::Deref(base) => {
+                if self.through_ref(e) {
+                    let msg = format!("cannot move out of `{text}`, which is behind a reference");
+                    Diagnostic::error("E0305", msg)
+                        .primary(span, format!("moves a `{ty}` out of a borrowed value"))
+                        .hint(borrow_hint(&text, suggest_ref_match))
+                } else if !self.rooted_in_variable(e) {
+                    Diagnostic::error("E0306", "cannot move a field out of a temporary value")
+                        .primary(span, format!("moves a `{ty}` out of a field"))
+                        .hint("store the value in a variable first, then take it apart with a pattern (`let` or `match`)")
+                } else {
+                    let base_text = self.cx.place_text(*base);
+                    let msg = format!("cannot move `{text}` out of `{base_text}`");
+                    let hint = if suggest_ref_match {
+                        borrow_hint(&text, true)
+                    } else {
+                        format!(
+                            "copy it with `{text}.clone()`, or take `{base_text}` apart with a pattern (`let` or `match`)"
+                        )
+                    };
+                    Diagnostic::error("E0306", msg)
+                        .primary(span, format!("moves a `{ty}` out of a field"))
+                        .hint(hint)
+                }
+            }
+            _ => return,
+        };
+        let d = match binding {
+            Some(b) => {
+                let b_span = self.cx.m.pat(b).span;
+                d.secondary(b_span, "this binding takes the value")
+            }
+            None => d,
+        };
+        self.cx.err(d);
+    }
+
+    /// Whether the place `e` is part of a variable (`p.a.0`), rather than
+    /// of a temporary (`f().0`).
+    fn rooted_in_variable(&self, e: ExprId) -> bool {
+        match &self.cx.m.expr(e).kind {
+            ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) | ExprKind::Deref(base) => {
+                self.rooted_in_variable(*base)
+            }
+            ExprKind::Name(_) => !self.cx.t.variant.contains_key(&e),
+            _ => false,
+        }
+    }
+
+    /// Whether the place `e` is reached through a reference (`*r`, or a
+    /// field reached by auto-deref).
+    fn through_ref(&self, e: ExprId) -> bool {
+        match &self.cx.m.expr(e).kind {
+            ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) => {
+                self.cx.t.tcx.pointee(self.cx.t.ty(*base)).is_some() || self.through_ref(*base)
+            }
+            ExprKind::Deref(_) => true,
+            _ => false,
+        }
+    }
+
+    /// The scrutinee of `match`, `if let`, `while let` or (`is_let`) a
+    /// `let` pattern, matched against `pats`. It is moved if a pattern
+    /// binds a value that isn't Copy.
+    fn scrutinee(&mut self, scrut: ExprId, pats: &[PatId], is_let: bool) {
+        let moving = pats
+            .iter()
+            .find_map(|p| self.cx.t.moving_binding(self.cx.m, *p));
+        if let Some(binding) = moving {
+            self.move_out(scrut, Some(binding), is_let);
+        }
+        self.visit(scrut);
+    }
+
+    /// Checks the parts of `e`.
+    fn visit(&mut self, e: ExprId) {
+        match &self.cx.m.expr(e).kind {
+            ExprKind::Int(_)
+            | ExprKind::Float(_)
+            | ExprKind::Bool(_)
+            | ExprKind::Char(_)
+            | ExprKind::Str(_)
+            | ExprKind::Unit
+            | ExprKind::Name(_)
+            | ExprKind::Continue
+            | ExprKind::Error => {}
+            ExprKind::Ref(_, a)
+            | ExprKind::Deref(a)
+            | ExprKind::Field(a, _)
+            | ExprKind::TupleField(a, _, _) => self.visit(*a),
+            ExprKind::Unary(_, a) => self.consumed(*a),
+            ExprKind::Binary(_, a, b) => {
+                self.consumed(*a);
+                self.consumed(*b);
+            }
+            ExprKind::Assign(_, lhs, rhs) => {
+                self.visit(*lhs);
+                self.consumed(*rhs);
+            }
+            ExprKind::Call(callee, args) => {
+                let prints = matches!(self.cx.t.res.get(callee), Some(Res::Builtin(_)))
+                    && !self.cx.t.variant.contains_key(&e);
+                for &a in args {
+                    // `print` arguments are only borrowed.
+                    if prints {
+                        self.visit(a)
+                    } else {
+                        self.consumed(a)
+                    }
+                }
+            }
+            ExprKind::MethodCall(recv, name, args) => {
+                match self.cx.t.method.get(&e).copied() {
+                    Some(MethodRes::Method(id))
+                        if self.cx.t.fn_info(id).receiver == Some(ReceiverKind::Value) =>
+                    {
+                        self.by_value_receiver(*recv, *name);
+                    }
+                    _ => self.visit(*recv),
+                }
+                for &a in args {
+                    self.consumed(a);
+                }
+            }
+            ExprKind::Tuple(elems) => {
+                for &el in elems {
+                    self.consumed(el);
+                }
+            }
+            ExprKind::StructLit(_, fields) => {
+                for f in fields {
+                    self.consumed(f.value);
+                }
+            }
+            ExprKind::If(cond, then, els) => {
+                self.consumed(*cond);
+                self.block(then);
+                if let Some(els) = els {
+                    self.consumed(*els);
+                }
+            }
+            ExprKind::IfLet(pat, scrut, then, els) => {
+                self.scrutinee(*scrut, &[*pat], false);
+                self.block(then);
+                if let Some(els) = els {
+                    self.consumed(*els);
+                }
+            }
+            ExprKind::WhileLet(pat, scrut, body) => {
+                self.scrutinee(*scrut, &[*pat], false);
+                self.block(body);
+            }
+            ExprKind::Match(scrut, arms) => {
+                let pats: Vec<PatId> = arms.iter().map(|a| a.pat).collect();
+                self.scrutinee(*scrut, &pats, false);
+                for arm in arms {
+                    if let Some(g) = arm.guard {
+                        let outer = self.guard.len();
+                        self.pat_bindings(arm.pat);
+                        self.consumed(g);
+                        self.guard.truncate(outer);
+                    }
+                    self.consumed(arm.body);
+                }
+            }
+            ExprKind::While(cond, body) => {
+                self.consumed(*cond);
+                self.block(body);
+            }
+            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
+            ExprKind::Break(v) | ExprKind::Return(v) => {
+                if let Some(v) = v {
+                    self.consumed(*v);
+                }
+            }
+        }
+    }
+
+    /// The receiver of a method that takes `self` by value is moved; a
+    /// receiver that is a reference would be moved out of (E0305).
+    fn by_value_receiver(&mut self, recv: ExprId, method: Ident) {
+        let recv_ty = self.cx.t.ty(recv);
+        if self.cx.t.tcx.pointee(recv_ty).is_none() {
+            self.consumed(recv);
+            return;
+        }
+        let recv_text = self.cx.place_text(recv);
+        let text = format!("*{recv_text}");
+        let msg = format!("cannot move out of `{text}`, which is behind a reference");
+        let label = format!("`{}` takes `self` by value", self.cx.name(method.sym));
+        let span = self.cx.span(recv);
+        self.cx.err(
+            Diagnostic::error("E0305", msg)
+                .primary(span, label)
+                .hint(format!(
+                    "call it on a copy: `{recv_text}.clone().{}(...)`",
+                    self.cx.name(method.sym)
+                )),
+        );
+        self.visit(recv);
+    }
+
+    /// Adds the variables bound by `p` to the guard set.
+    fn pat_bindings(&mut self, p: PatId) {
+        if let Some(&l) = self.cx.t.pat_local.get(&p) {
+            self.guard.push(l);
+        }
+        let subs: Vec<PatId> = match &self.cx.m.pat(p).kind {
+            PatKind::Tuple(subs) | PatKind::Or(subs) => subs.clone(),
+            PatKind::Variant { args, .. } => args.clone().unwrap_or_default(),
+            PatKind::Struct { fields, .. } => fields.iter().map(|f| f.pat).collect(),
+            PatKind::Binding(_) | PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => vec![],
+        };
+        for s in subs {
+            self.pat_bindings(s);
+        }
+    }
+}
+
+/// The hint for a move out of `text` that should borrow instead. For a
+/// scrutinee, matching on a reference makes the bindings references. A
+/// dereference `*r` is suggested as `r` itself, since `.clone()` and
+/// matching see through references.
+fn borrow_hint(text: &str, scrutinee: bool) -> String {
+    match (text.strip_prefix('*'), scrutinee) {
+        (Some(r), true) => {
+            format!("match on `{r}` itself to bind references instead, or on `{r}.clone()`")
+        }
+        (None, true) => {
+            format!("match on `&{text}` to bind references instead, or on `{text}.clone()`")
+        }
+        (Some(r), false) => {
+            format!("use the reference `{r}` itself, or copy the value with `{r}.clone()`")
+        }
+        (None, false) => format!("borrow it with `&{text}`, or copy it with `{text}.clone()`"),
+    }
+}
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index c401730..804c1ba 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -2,7 +2,7 @@ use std::collections::HashMap;
 
 use ferro_diag::Span;
 use ferro_syntax::Symbol;
-use ferro_syntax::ast::{ExprId, FnDecl, Item, Module, PatId, ReceiverKind};
+use ferro_syntax::ast::{ExprId, FnDecl, Item, Module, PatId, PatKind, ReceiverKind};
 
 use crate::{FmtPiece, Ty, TyCtx};
 
@@ -64,6 +64,9 @@ pub enum MethodRes {
     Method(FnId),
     /// `Type.f(args)`: an associated function (no receiver).
     Assoc(FnId),
+    /// `x.clone()` on a type without its own `clone` method: a copy of
+    /// the receiver, which is borrowed (through any references).
+    Clone,
 }
 
 #[derive(Clone, Debug)]
@@ -137,4 +140,27 @@ impl Tables {
     pub fn fn_info(&self, id: FnId) -> &FnInfo {
         &self.fns[id.0 as usize]
     }
+
+    /// The first binding in `pat` that takes a value that isn't Copy by
+    /// value. Matching such a pattern moves the whole scrutinee; bindings
+    /// made through a reference are references, which are Copy.
+    pub fn moving_binding(&self, m: &Module, pat: PatId) -> Option<PatId> {
+        match &m.pat(pat).kind {
+            PatKind::Binding(_) => {
+                let local = self.pat_local.get(&pat)?;
+                (!self.tcx.is_copy(self.local(*local).ty)).then_some(pat)
+            }
+            PatKind::Tuple(subs) | PatKind::Or(subs) => {
+                subs.iter().find_map(|&s| self.moving_binding(m, s))
+            }
+            PatKind::Variant { args, .. } => args
+                .iter()
+                .flatten()
+                .find_map(|&s| self.moving_binding(m, s)),
+            PatKind::Struct { fields, .. } => {
+                fields.iter().find_map(|f| self.moving_binding(m, f.pat))
+            }
+            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => None,
+        }
+    }
 }
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `moves.fe`, `move_errors.fe`, `move_out_errors.fe`, the updated run programs, the borrowck unit tests (`straight_line_moves`, `moves_are_flow_sensitive`, `patterns_consume_the_scrutinee`, `entry_states`), the sema tests `moves_of_whole_variables_only` and `clone_works_on_every_type`, the FIR pretty test `moves_consumes_and_clones` and the validator test `moves_take_whole_locals`.

- [ ] **Step 5: Update the language documentation**

Add the moves, flow, whole-variable, patterns-and-moves and `.clone()` sections to chapter 10, a "Copying and moving" note to the tuples chapter, update the structs and pattern-matching chapters, and add E0301 and E0305–E0307 to the errors chapter and the README.

Modify `docs/language/06-tuples.md`:

````diff
diff --git a/docs/language/06-tuples.md b/docs/language/06-tuples.md
index 6747818..69c1676 100644
--- a/docs/language/06-tuples.md
+++ b/docs/language/06-tuples.md
@@ -62,7 +62,10 @@ println("{:?}", (255, (2.5, 'z'), ()))   // (255, (2.5, 'z'), ())
 println("{:?}", (42,))                   // (42,)
 ```
 
+## Copying and moving
+
+A tuple of scalars (or references) is copied when it is assigned or passed. A tuple that holds a struct or an enum *moves* instead, like the values inside it; see [Moves](10-ownership.md#moves).
+
 ## What tuples can't do yet
 
 - `==` and `<` don't work on tuples (E0219); compare the fields.
-- For now a tuple is always copied when it is assigned or passed. Once ownership arrives (Plan 3), a tuple that contains a non-copyable value will move instead.
````

Modify `docs/language/07-structs-and-methods.md`:

````diff
diff --git a/docs/language/07-structs-and-methods.md b/docs/language/07-structs-and-methods.md
index 75838d0..683ca05 100644
--- a/docs/language/07-structs-and-methods.md
+++ b/docs/language/07-structs-and-methods.md
@@ -70,7 +70,7 @@ fn origin() -> Point {
 }
 ```
 
-For now a struct is copied when it is assigned or passed. With ownership (Plan 3), structs will **move** instead: after `let b = a`, `a` can no longer be used, and you write `a.clone()` to keep both.
+A struct **moves** when it is assigned, passed or returned: after `let b = a`, `a` can no longer be used (E0301). Write `let b = a.clone()` to keep both. See [Moves](10-ownership.md#moves).
 
 ## Printing
 
@@ -130,9 +130,9 @@ The first parameter decides what the method receives:
 |---|---|---|
 | `&self` | a reference to the value | no |
 | `&mut self` | a mutable reference to the value | yes, and the caller sees the change |
-| `self` | its own copy of the value | only its copy |
+| `self` | the value itself, moved in | only its own value |
 
-You never write `&` at the call site: `c.bump()` borrows `c` automatically. Calling a `&mut self` method needs a value you're allowed to modify, so `c` must be a `var` (E0302 otherwise). Inside a method, `self.field` reads and writes go through the reference; assigning a field through `&self`, and calling a `&mut self` method from a `&self` method, are E0302. A by-value `self`, like any parameter, is immutable and can't be declared with `var`; to change it, copy it into a variable first (`var s = self`), which is what the E0208 and E0302 hints suggest. Functions can take references too; see [chapter 10](10-ownership.md).
+You never write `&` at the call site: `c.bump()` borrows `c` automatically. Calling a `&mut self` method needs a value you're allowed to modify, so `c` must be a `var` (E0302 otherwise). Inside a method, `self.field` reads and writes go through the reference; assigning a field through `&self`, and calling a `&mut self` method from a `&self` method, are E0302. A by-value `self` takes the value, so the caller can't use it after the call (call it on `c.clone()` to keep `c`). Like any parameter, `self` is immutable and can't be declared with `var`; to change it, move it into a variable first (`var s = self`), which is what the E0208 and E0302 hints suggest. Functions can take references too; see [chapter 10](10-ownership.md).
 
 A method can be called on any expression of the right type, including a temporary: `Counter.new(2).get()`, or `Rect { w: 2.0, h: 0.25 }.area()`.
 
````

Modify `docs/language/09-pattern-matching.md`:

```diff
diff --git a/docs/language/09-pattern-matching.md b/docs/language/09-pattern-matching.md
index b9b234e..9910249 100644
--- a/docs/language/09-pattern-matching.md
+++ b/docs/language/09-pattern-matching.md
@@ -115,6 +115,8 @@ The scrutinee is evaluated again before each iteration. `break` and `continue` w
 
 The left side of `let` is a pattern too, but it must match **every** possible value. This is called being *irrefutable*. Examples are `let (a, _) = pair`, `let Point { x, .. } = p`, and a variant of an enum that has only one variant. A pattern that can fail, such as `let Circle(r) = s` or `let 1 = n`, is E0403. Use `if let` or `match` for those. (See [below](#patterns-in-let-exactly) for how this is decided.)
 
+A pattern that binds a struct or an enum by value takes the matched value apart, so the value is moved; see [Patterns and moves](10-ownership.md#patterns-and-moves).
+
 ## Matching through references
 
 When a pattern like `Circle(r)` meets a reference (for example `self` in a `&self` method, a `&T` parameter, or a scrutinee written `&x` or `&mut x`), it looks through the reference to the value. Variables bound below that point copy fields that are scalars or tuples of scalars. Other fields (structs and enums) are bound as references of the same kind:
```

Modify `docs/language/10-ownership.md`:

````diff
diff --git a/docs/language/10-ownership.md b/docs/language/10-ownership.md
index 3ebb0ef..75b48b3 100644
--- a/docs/language/10-ownership.md
+++ b/docs/language/10-ownership.md
@@ -2,7 +2,144 @@
 
 Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call or `match` that made it.
 
-This chapter is being written together with the feature. References and borrowing work today. Moves, `.clone()`, the aliasing rules and drops are *planned* (Plan 3; see [below](#ownership-and-moves-planned)). Until moves arrive, every value is copied when it is assigned or passed.
+This chapter is being written together with the feature. Moves, `.clone()` and references work today. The aliasing rules, `Box` and drops are *planned* (Plan 3; see [below](#still-to-come-planned)).
+
+## Moves
+
+Some values are *copied* when you assign or pass them, and the rest are *moved*:
+
+- **Copied:** integers, floats, `bool`, `char`, `()`, references, and tuples made only of these.
+- **Moved:** structs, enums (even ones with no data), and tuples that hold a struct or an enum.
+
+After a value has moved, the variable it came from can't be used any more. Using it is E0301:
+
+```ferro
+type Point struct {
+    x: int
+    y: int
+}
+
+fn show(p: Point) {
+    println("{:?}", p)
+}
+
+fn main() {
+    let p = Point { x: 1, y: 2 }
+    let q = p              // `p` moves into `q`
+    show(q)                // `q` moves into `show`
+    println("{:?}", q)     // error[E0301]: use of moved value `q`
+}
+```
+
+A value moves wherever it is used as a whole: a `let` initializer, the right side of `=`, a function or method argument, a `return` value or block result, a field of a struct literal, an element of a tuple, an enum variant's field, a `break` value, and the receiver of a method that takes `self` by value.
+
+Some uses only look at a value and never move it:
+
+- printing it with `print`, `println` or `eprintln`;
+- borrowing it with `&` or `&mut`, and calling `&self` or `&mut self` methods on it;
+- reading one of its fields, such as `p.x`;
+- `.clone()`;
+- matching on it, unless a pattern takes a struct or enum out of it (see [below](#patterns-and-moves)).
+
+### Moves follow the flow of the program
+
+The compiler tracks moves through `if`, `match` and loops. A value moved in one branch can still be used in the other, but not after the branches join:
+
+```ferro
+fn main() {
+    let p = Point { x: 1, y: 2 }
+    if p.x > 0 {
+        show(p)
+    } else {
+        println("kept {:?}", p)    // fine: `p` only moved in the other branch
+    }
+    println("{:?}", p)             // error[E0301]: `p` may have moved above
+}
+```
+
+A move inside a loop is an error when the loop can come back to it, because the next iteration would use the moved value. Leaving the loop right after the move (with `break` or `return`) is fine.
+
+A `var` that has moved can be given a new value, and then it can be used again:
+
+```ferro
+var v = Point { x: 3, y: 4 }
+show(v)
+v = Point { x: 5, y: 6 }
+println("{:?}", v)             // fine
+```
+
+Assigning to a field of a moved variable (`v.x = 1`) is still E0301: there is no value to change.
+
+### Only whole variables move
+
+A move takes a whole variable. You can't move a struct or enum out of a field (`p.at`, `t.0`, E0306) or out of something you only borrowed (`*r`, `r.at` with `r: &T`, `self.at` in a `&self` method, E0305). Reading Copy fields is always fine, and so is borrowing:
+
+```ferro
+fn first(l: &Line) -> Point {
+    l.a                    // error[E0305]: `l` is only borrowed
+}
+
+fn split(l: Line) -> Point {
+    let a = l.a            // error[E0306]: cannot move `l.a` out of `l`
+    let n = l.a.x          // fine: `int` is copied
+    a
+}
+```
+
+To get the field anyway, copy it with `.clone()`, or take the whole value apart with a pattern: `let Line { a, b } = l` moves `l` and gives you both fields.
+
+A method that takes `self` by value moves its receiver, so it can't be called through a reference either (E0305). Call it on a copy: `r.clone().into_pair()`.
+
+### Patterns and moves
+
+A pattern in `match`, `if let`, `while let` or `let` binds parts of a value. Parts that are copied (scalars, references) are just read. If a pattern binds a struct or an enum *by value*, it takes the matched value apart, so the whole value moves, but only on the path where that arm runs:
+
+```ferro
+let s = Shape.Seg(Point { x: 0, y: 0 }, Point { x: 2, y: 3 })
+match s {
+    Circle(_, r) => println("radius {}", r)    // only copies `r`
+    Seg(a, b) => show(a)                       // moves `s`
+    Empty => {}
+}
+```
+
+After this `match`, `s` may have moved, so using it is E0301. If no arm binds a struct or enum by value, the value is left as it was and can be used afterwards. Matching on a reference never moves: its bindings are references (see [Matching on references](#matching-on-references)).
+
+A pattern can only take apart a whole variable, or a value computed on the spot such as a function result. Matching on a field (`match l.a`) with a pattern that would move is E0306, and matching on `*r` is E0305. Match on `&l.a` or `r` instead to bind references.
+
+A `while let` that moves its value needs a new one before the next iteration:
+
+```ferro
+var st = State.Running(Point { x: 0, y: 1 })
+while let Running(p) = st {
+    st = step(Running(p))     // `st` moved above; give it a new value
+}
+```
+
+A guard may read the variables its arm binds, but not move them (E0307). If the guard fails, the next arm is tried on the same value, which is still needed whole:
+
+```ferro
+match st {
+    Running(p) if p.x >= 3 => Done(p.x)    // fine: reads `p`
+    Running(p) if finish(p) => Done(0)     // error[E0307]: moves `p`
+    other => other
+}
+```
+
+## `.clone()`
+
+Every value has a `.clone()` method that returns a copy of it. It borrows its receiver, so the original stays usable:
+
+```ferro
+let a = Point { x: 1, y: 2 }
+let b = a.clone()
+show(a)
+show(b)
+```
+
+`.clone()` works on structs, enums, tuples and scalars, and looks through references: on a `r: &Point`, `r.clone()` is a `Point`. A type that defines its own `clone` method uses that one instead.
+
+Today every value is stored inline, so a clone is a plain copy of the bytes. Once `Box` arrives (Plan 3), cloning a value that holds boxes copies what they point to, too.
 
 ## References
 
@@ -114,10 +251,9 @@ if let Circle(c, _) = &s {
 
 The same happens when the value matched is already a reference, such as a `&self` receiver or a `&T` parameter. See [Matching through references](09-pattern-matching.md#matching-through-references) in chapter 9.
 
-## Ownership and moves (*planned*)
+## Still to come (*planned*)
 
 The rest of Plan 3 adds:
 
-- **Moves.** Scalars, tuples of scalars and references are copied. Every other value (structs, enums, `Box`) *moves* when it is assigned, passed or returned, and using a variable after it has moved will be an error. `.clone()` will make an explicit copy.
 - **Aliasing rules.** Within one call, a place borrowed with `&mut` can't be used by any other argument. While a `match` binding borrows a place, that place can't be changed.
 - **`Box[T]`** for heap allocation and recursive types, with deterministic **drops** that free memory at the end of a scope.
````

Modify `docs/language/13-errors.md`:

```diff
diff --git a/docs/language/13-errors.md b/docs/language/13-errors.md
index 9456f3c..54515a6 100644
--- a/docs/language/13-errors.md
+++ b/docs/language/13-errors.md
@@ -74,10 +74,14 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 
 | Code | Meaning |
 |---|---|
+| E0301 | Using a value after it has been moved: read, borrowed, printed, matched, moved again, or a field of it assigned. Also reported when the move happens on only some paths (in one branch of an `if`, or in an earlier iteration of a loop). Assign the variable a new value first, or move a `.clone()` |
 | E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method) |
+| E0305 | Moving a struct or enum out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference, or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value |
+| E0306 | Moving a struct or enum out of a field of a value (`p.name`, `t.0`, `f().0`), including a `match`, `if let`, `while let` or `let` pattern on a field that binds a struct or enum by value. Copy the field with `.clone()`, take the whole value apart with a pattern, or match on `&p.name` |
+| E0307 | A `match` guard that moves a variable bound by its own arm, e.g. `Some(p) if consume(p)`. Borrow it in the guard instead |
 | E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |
 
-The other ownership errors (moves and aliasing) arrive later in Plan 3.
+The aliasing errors arrive later in Plan 3. E0301 is reported by the borrow checker, which runs after type checking: it only appears once a program has no other errors.
 
 ## Patterns (E04xx)
 
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 5657a85..7c4ded0 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -38,7 +38,7 @@ $ ferro run fib.fe
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
 9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
-10. [Ownership and references](10-ownership.md): `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references
+10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references
 11. Boxes (*planned*): `Box[T]`, recursive types, drops
 12. [The `ferro` tool](12-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 13. [Error reference](13-errors.md): every compiler error code and what it means
@@ -59,7 +59,8 @@ $ ferro run fib.fe
 | `match`, `if let`, `while let`, all pattern forms | Implemented |
 | Exhaustiveness and unreachable-arm checking | Implemented |
 | References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references | Implemented |
-| Ownership: moves, `.clone()`, aliasing checks, `Box`, drops | Planned (Plan 3) |
+| Moves, use-after-move checks, `.clone()` | Implemented |
+| Aliasing checks, `Box`, drops | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: moves (Operand::Move, pattern consumption, .clone(), E0305-E0307) and borrowck crate with E0301"
```

---

### Task 3: Aliasing: conflicting borrows in one call (E0303), places borrowed by match bindings (E0304)

Adds spec §2.6.4 in the new `ferro_sema/src/own/alias.rs`, run from `check_fn` after `check_moves`.

- **Paths:** a place expression becomes a root local plus steps (`Field`, tuple `Index`, `Deref`), with auto-deref steps added from the base's type. Two paths overlap when one is a prefix of the other. A reference-typed place in a value position (passing `r`) borrows `*r` with the reference's mutability.
- **Accesses:** each argument yields a list of uses (`Read`, `Move`, `Assign`, `Shared`, `Mut`). A use is *lasting* if the argument passes the borrow to the call (a top-level `&x`, a reference argument, an auto-ref'd receiver, a `print` argument, or a block tail/branch/arm yielding one); otherwise it is *transient* and ends while the argument is evaluated.
- **E0303 within one call** (functions, builtins, methods with the receiver as argument 0, associated functions). For an earlier argument's use `a` and a later one's `b` on overlapping paths: lasting vs lasting follows "one `&mut` or many `&`"; lasting `a` vs transient `b` conflicts if `a` is `&mut`, or if `a` is `&` and `b` changes the place; transient `a` vs lasting `b` conflicts only if `a` is a move; transient vs transient never conflicts. `print` arguments are shared borrows. Only the first conflicting pair per call is reported.
- **Two-phase receivers:** an auto-ref'd `&mut self` receiver is only reserved while the arguments run, so `p.set_x(p.x + p.y)` is fine but `a.m(&a)`, `a.eat(a)` and `a.put({ a.n = 2; 1 })` are E0303. An explicit `&mut p` argument is not two-phase.
- **E0304 while a binding borrows:** in an arm (guard and body) of `match`/`if let`/`while let` whose scrutinee is `&place`, `&mut place` or a reference place, and whose pattern binds a reference, moving, assigning or `&mut`-borrowing an overlapping path is E0304 (including a `&mut self` auto-ref and passing the matched `&mut` reference on). Under `&mut` bindings, a `&` borrow (or printing) is E0304 too. Copy reads are allowed.
- **Diagnostics:** the primary label is on the later access, the secondary on the earlier borrow or the binding ("`l` mutably borrows from `*t` until the end of the arm"), with a note and, where there is a mechanical fix, a hint (read into a `let` first, `.clone()`, assign before the call, borrow only the needed fields). Errors inside nested arms are deduplicated by code and primary span.

**Files:**
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/own.rs`
- Create: `crates/ferro_sema/src/own/alias.rs`
- Modify: `docs/language/10-ownership.md`
- Modify: `docs/language/13-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/alias_errors.fe`
- Test: `tests/run/aliasing_ok.fe`

**Interfaces:**
- Consumes: Task 2's `own.rs` walker conventions, `place_text`, `MethodRes::Clone`; Task 1's reference types.
- Produces:
  - `own/alias.rs` (`mod alias` in `own.rs`): `Checker::check_aliasing(&Block)`, called from `check_fn`. Internal: `Step::{Field(Symbol), Index(u32), Deref}`, `Path { root: LocalId, steps: Vec<Step> }` with `overlaps(&Path) -> bool` and `deref(usize) -> Path`; `Access::{Read, Move, Assign, Shared, Mut}`; `Use { path, access, span, text, lasting, receiver: Option<Symbol> }`; the `Uses` collector (`value`, `place`, `receiver`, `scrutinee`, `transient`); the `AliasCheck` walker (`call`, `method_call`, `check_call`, `held`, `check_arm`); `Held`; `call_conflicts(&Use, &Use) -> bool`.
  - `Checker::{path_of(ExprId) -> Option<Path>, auto_deref_path, ref_levels(ExprId) -> usize, ref_binding(PatId) -> Option<PatId>}`. Task 5 extends `Uses::value` for converted arguments.
  - Error codes: E0303, E0304.

- [ ] **Step 1: Write the failing tests**

Add the programs below. `alias_errors.fe` has one case per rule. `aliasing_ok.fe` is the other half: programs that must stay accepted (disjoint fields, many shared borrows, two-phase receivers, a nested call's borrow ending, mutating through `&mut` bindings). It already passes, and guards Step 3 against false positives.

Create `tests/fail/alias_errors.fe`:

```ferro
// E0303: the arguments of one call borrow overlapping places in
// conflicting ways. E0304: an arm changes the place its bindings borrow.
type Point struct {
    x: int
    y: int
}

type Line struct {
    a: Point
    b: Point
}

type Tree enum {
    Node(left: Point, right: Point)
    Leaf
}

impl Point {
    fn sum(&self) -> int { self.x + self.y }
    fn shift(&mut self, d: int) { self.x += d }
    fn absorb(&mut self, other: &mut Point) { self.x += other.x }
    fn take_from(&mut self, other: &Point) { self.x += other.x }
    fn merge(into: &mut Point, from: &mut Point) { into.x += from.x }
}

fn swap(a: &mut int, b: &mut int) {}
fn both(a: &mut Point, b: &Point) {}
fn mut_and_int(p: &mut Point, n: int) {}
fn shared_and_owned(p: &Point, q: Point) {}
fn whole_and_field(l: &mut Line, p: &mut Point) {}
fn set(n: &mut int, v: int) {}
fn take(t: Tree) {}
fn touch(t: &mut Tree) {}

// ----- E0303 -------------------------------------------------------------

fn mut_mut() {
    var a = 1
    swap(&mut a, &mut a) // error: E0303 @ 39
}

fn mut_shared() {
    var p = Point { x: 1, y: 2 }
    both(&mut p, &p) // error: E0303 @ 44
}

fn mut_read() {
    var p = Point { x: 1, y: 2 }
    mut_and_int(&mut p, p.x) // error: E0303 @ 49
}

fn shared_move() {
    let p = Point { x: 1, y: 2 }
    shared_and_owned(&p, p) // error: E0303 @ 54
}

fn receiver_mut_mut() {
    var a = Point { x: 1, y: 2 }
    a.absorb(&mut a) // error: E0303 @ 59
}

fn receiver_mut_shared() {
    var a = Point { x: 1, y: 2 }
    a.take_from(&a) // error: E0303 @ 64
}

fn same_param_twice(n: &mut int) {
    swap(n, n) // error: E0303 @ 68
}

fn field_prefix() {
    var l = Line { a: Point { x: 1, y: 2 }, b: Point { x: 3, y: 4 } }
    whole_and_field(&mut l, &mut l.a) // error: E0303 @ 73
}

fn assign_in_argument() {
    var a = 1
    set(&mut a, { a = 5; 6 }) // error: E0303 @ 78
}

fn print_then_assign() {
    var p = Point { x: 1, y: 2 }
    let q = Point { x: 3, y: 4 }
    println("{:?} {}", p, { p = q; 1 }) // error: E0303 @ 84
}

fn assoc_call(r: &mut Point) {
    Point.merge(r, r) // error: E0303 @ 88
}

// ----- E0304 -------------------------------------------------------------

fn assign_in_arm(t: &mut Tree) {
    match t {
        Tree.Node(l, _) => {
            *t = Tree.Leaf // error: E0304 @ 96
            l.x += 1
        }
        Tree.Leaf => {}
    }
}

fn move_in_arm() {
    let t = Tree.Node(Point { x: 1, y: 2 }, Point { x: 3, y: 4 })
    if let Tree.Node(l, _) = &t {
        take(t) // error: E0304 @ 106
        println("{}", l.x)
    }
}

fn mut_borrow_in_arm() {
    var t = Tree.Node(Point { x: 1, y: 2 }, Point { x: 3, y: 4 })
    match &t {
        Tree.Node(l, r) => touch(&mut t) // error: E0304 @ 114
        Tree.Leaf => {}
    }
}

fn shared_borrow_under_mut(t: &mut Tree) {
    while let Tree.Node(l, _) = t {
        l.x += 1
        println("{:?}", t) // error: E0304 @ 122
        return
    }
}

fn mut_self_call_in_arm() {
    var l = Line { a: Point { x: 1, y: 2 }, b: Point { x: 3, y: 4 } }
    match &l {
        Line { a, b } => l.a.shift(a.x) // error: E0304 @ 130
    }
}

fn pass_mut_ref_in_arm(t: &mut Tree) {
    if let Tree.Node(l, _) = t {
        l.x += 1
        touch(t) // error: E0304 @ 137
    }
}

fn shared_under_mut_match() {
    var t = Tree.Leaf
    match &mut t {
        Tree.Node(l, _) => println("{:?} {:?}", l, &t) // error: E0304 @ 144
        Tree.Leaf => {}
    }
}

fn main() {}
```

Create `tests/run/aliasing_ok.fe`:

```ferro
// What the aliasing rules allow: borrows of disjoint places, any number
// of shared borrows, reads next to shared borrows, borrows that end
// before the next argument, and changes made through a match's bindings.
type Point struct {
    x: int
    y: int
}

type Line struct {
    a: Point
    b: Point
}

type Count enum {
    More(n: int)
    Done
}

type Tree enum {
    Node(left: Point, right: Point)
    Leaf
}

impl Point {
    fn sum(&self) -> int { self.x + self.y }
    fn set_x(&mut self, x: int) { self.x = x }
    fn add(&mut self, other: &Point) {
        self.x += other.x
        self.y += other.y
    }
}

fn swap(a: &mut int, b: &mut int) {
    let t = *a
    *a = *b
    *b = t
}

fn swap_points(a: &mut Point, b: &mut Point) {
    swap(&mut a.x, &mut b.x)
    swap(&mut a.y, &mut b.y)
}

fn total(a: &Point, b: &Point, c: &Line) -> int {
    a.sum() + b.sum() + c.a.sum() + c.b.sum()
}

fn scaled(p: &Point, k: int) -> int { p.sum() * k }

fn bump(n: &mut int) -> int {
    *n += 1
    *n
}

fn add_from(k: int, n: &mut int) { *n += k }

fn main() {
    // Disjoint fields can be borrowed `&mut` together.
    var p = Point { x: 1, y: 2 }
    swap(&mut p.x, &mut p.y)
    println("{:?}", p)
    var l = Line { a: Point { x: 1, y: 2 }, b: Point { x: 3, y: 4 } }
    swap_points(&mut l.a, &mut l.b)
    swap(&mut l.a.x, &mut l.b.y)
    println("{:?}", l)

    // Any number of shared borrows, of the same place or overlapping ones.
    println("{}", total(&l.a, &l.a, &l))

    // Copy reads next to shared borrows.
    println("{}", scaled(&p, p.x))
    println("{} {}", p.sum(), p.x)

    // A `&mut self` receiver may read itself in its arguments: the
    // arguments are evaluated before the method borrows it.
    p.set_x(p.x + p.y)
    println("{:?}", p)
    // A borrow inside a nested call ends when that call returns, and a
    // read made before a `&mut` borrow is fine.
    var n = 1
    add_from(bump(&mut n), &mut n)
    println("{}", n)
    add_from(n, &mut n)
    println("{}", n)
    // Different variables never overlap.
    var q = Point { x: 10, y: 20 }
    q.add(&p)
    println("{:?}", q)

    // Mutating through the bindings of a `&mut` match.
    var t = Tree.Node(Point { x: 1, y: 2 }, Point { x: 3, y: 4 })
    match &mut t {
        Tree.Node(left, right) => {
            left.set_x(100)
            right.y += left.x
            swap(&mut left.y, &mut right.x)
        }
        Tree.Leaf => {}
    }
    // The scrutinee is usable again after the arm.
    println("{:?}", t)
    if let Tree.Node(left, _) = &mut t {
        left.add(&q)
    }
    t = Tree.Leaf
    println("{:?}", t)

    // Reading the scrutinee is fine while shared bindings borrow it.
    let u = Tree.Node(Point { x: 5, y: 6 }, Point { x: 7, y: 8 })
    match &u {
        Tree.Node(left, right) => println("{} {:?} {}", left.sum(), u, total(left, right, &l))
        Tree.Leaf => {}
    }

    // Arms whose bindings are copies don't borrow the scrutinee.
    var c = Count.More(1)
    while let Count.More(k) = &c {
        print("{} ", k)
        c = if k > 4 { Count.Done } else { Count.More(k * 2) }
    }
    println("{:?}", c)
}

// expect:
// Point { x: 2, y: 1 }
// Line { a: Point { x: 2, y: 4 }, b: Point { x: 1, y: 3 } }
// 22
// 6
// 3 2
// Point { x: 3, y: 1 }
// 4
// 8
// Point { x: 13, y: 21 }
// Node(Point { x: 100, y: 3 }, Point { x: 2, y: 104 })
// Leaf
// 11 Node(Point { x: 5, y: 6 }, Point { x: 7, y: 8 }) 36
// 1 2 4 8 Done
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `alias_errors.fe` reports `expected [...] got []`; every other test passes, including the new `aliasing_ok.fe`.

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_sema/src/own/alias.rs` is new.

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 2f154fd..46c2758 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -482,6 +482,7 @@ impl Checker<'_> {
         self.coerce(body_ty, info.sig.ret, span);
         self.check_ref_escapes(&f.body);
         self.check_moves(&f.body);
+        self.check_aliasing(&f.body);
     }
 
     // ----- helpers -------------------------------------------------------
@@ -1126,6 +1127,100 @@ type L struct { a: P, b: P }
         );
     }
 
+    #[test]
+    fn conflicting_borrows_in_a_call() {
+        let fns = "fn two(a: &mut int, b: &mut int) {}\nfn mr(a: &mut P, k: int) {}\nfn sm(a: &P, b: &mut int) {}\nfn ss(a: &P, b: &P) {}\nfn mv(a: &P, p: P) {}\nfn get(a: &mut int) -> int { 1 }\nfn sk(k: int, a: &mut int) {}\n";
+        let alias = |body: &str| {
+            with_point(&format!(
+                "{fns}fn f(r: &mut int) {{ var p = P {{ x: 1, y: 2 }}\n var n = 1\n {body} }}"
+            ))
+        };
+        // Disjoint places, shared borrows, and borrows that end in a
+        // nested call are fine.
+        for body in [
+            "two(&mut p.x, &mut p.y)",
+            "ss(&p, &p)",
+            "sm(&p, &mut n)",
+            "mr(&mut p, n)",
+            "sk(p.x, &mut p.x)",
+            "sk(get(&mut n), &mut n)",
+            "n = p.sum()",
+            "two(r, &mut n)",
+            "println(\"{:?} {}\", p, p.x)",
+        ] {
+            assert_eq!(alias(body), Vec::<&str>::new(), "in {body}");
+        }
+        assert_eq!(alias("two(&mut n, &mut n)"), ["E0303"]);
+        assert_eq!(alias("two(r, r)"), ["E0303"]);
+        assert_eq!(alias("two(&mut p.x, &mut p.x)"), ["E0303"]);
+        assert_eq!(alias("mr(&mut p, p.x)"), ["E0303"]);
+        assert_eq!(alias("mr(&mut p, p.sum())"), ["E0303"]);
+        assert_eq!(alias("sm(&p, &mut p.x)"), ["E0303"]);
+        assert_eq!(alias("mv(&p, p)"), ["E0303"]);
+        assert_eq!(alias("two(&mut n, &mut { n = 2; n })"), ["E0303"]);
+        assert_eq!(alias("println(\"{} {}\", n, { n = 2; 1 })"), ["E0303"]);
+        // Receivers: `&mut self` conflicts with borrows passed alongside,
+        // but is only reserved while its arguments are evaluated, so they
+        // may read it (a two-phase borrow).
+        let recv = |body: &str| {
+            codes(&format!(
+                "type C struct {{ n: int }}\nimpl C {{\n fn take(&mut self, o: &C) {{}}\n fn put(&mut self, k: int) {{}}\n fn eat(&mut self, o: C) {{}}\n}}\nfn main() {{ var c = C {{ n: 1 }}\n {body} }}"
+            ))
+        };
+        assert_eq!(recv("c.put(c.n + 1)"), Vec::<&str>::new());
+        assert_eq!(recv("c.take(&c)"), ["E0303"]);
+        assert_eq!(recv("c.eat(c)"), ["E0303"]);
+        assert_eq!(recv("c.put({ c.n = 2; 1 })"), ["E0303"]);
+    }
+
+    #[test]
+    fn match_bindings_keep_their_place_borrowed() {
+        let src = |body: &str| {
+            with_point(&format!(
+                "type T enum {{ Two(a: P, b: P), Zero }}\nfn take(t: T) {{}}\nfn touch(t: &mut T) {{}}\nfn look(t: &T) {{}}\nfn bad(t: &mut T) -> bool {{ true }}\nfn f(r: &mut T) {{ var t = T.Zero\n {body} }}"
+            ))
+        };
+        // Through the bindings, and after the arm, anything goes.
+        assert_eq!(
+            src(
+                "match &mut t { T.Two(a, b) => { a.shift()\n b.x = a.x }\n T.Zero => {} }\n touch(&mut t)\n t = T.Zero"
+            ),
+            Vec::<&str>::new()
+        );
+        // Shared bindings allow reads and shared borrows of the place.
+        assert_eq!(
+            src("if let T.Two(a, _) = &t { look(&t)\n println(\"{:?} {}\", t, a.x) }"),
+            Vec::<&str>::new()
+        );
+        // Bindings that are copies borrow nothing.
+        assert_eq!(
+            src("match &mut t { T.Two(P { x, .. }, _) => { t = T.Zero }\n T.Zero => {} }"),
+            Vec::<&str>::new()
+        );
+        assert_eq!(
+            src("match &t { T.Two(a, _) => { t = T.Zero }\n T.Zero => {} }"),
+            ["E0304"]
+        );
+        assert_eq!(
+            src("match &t { T.Two(a, _) => take(t)\n T.Zero => {} }"),
+            ["E0304"]
+        );
+        assert_eq!(src("if let T.Two(a, _) = &t { touch(&mut t) }"), ["E0304"]);
+        assert_eq!(src("if let T.Two(a, _) = r { look(&*r) }"), ["E0304"]);
+        assert_eq!(src("while let T.Two(a, _) = r { touch(r) }"), ["E0304"]);
+        assert_eq!(src("if let T.Two(a, _) = &mut t { look(&t) }"), ["E0304"]);
+        // Guards are part of the arm.
+        assert_eq!(
+            src("match &mut t { T.Two(a, _) if bad(&mut t) => {}\n _ => {} }"),
+            ["E0304"]
+        );
+        // A `&mut self` method call on an overlapping place.
+        assert_eq!(
+            src("if let T.Two(a, _) = &t { if let T.Two(c, d) = &mut t { c.shift() } }"),
+            ["E0304"]
+        );
+    }
+
     #[test]
     fn clone_works_on_every_type() {
         ok(
```

Modify `crates/ferro_sema/src/own.rs`:

```diff
diff --git a/crates/ferro_sema/src/own.rs b/crates/ferro_sema/src/own.rs
index 691cb8a..887b42f 100644
--- a/crates/ferro_sema/src/own.rs
+++ b/crates/ferro_sema/src/own.rs
@@ -6,7 +6,10 @@
 //!   lifetimes are needed;
 //! - what may be moved (E0305, E0306, E0307). Only whole variables are
 //!   moved, so the flow-sensitive check in `ferro_borrowck` (E0301) only
-//!   has to track whole variables.
+//!   has to track whole variables;
+//! - aliasing (E0303, E0304), in the `alias` submodule.
+
+mod alias;
 
 use ferro_diag::Diagnostic;
 use ferro_syntax::ast::*;
```

Create `crates/ferro_sema/src/own/alias.rs`:

```rust
//! Aliasing rules: a place borrowed `&mut` is reachable through one name
//! only, and a place borrowed `&` doesn't change while it is borrowed.
//!
//! References live only for one call or one match arm, so the rules need
//! no lifetimes:
//!
//! - E0303: the arguments of one call (including an auto-ref'd receiver)
//!   must not borrow overlapping places in conflicting ways;
//! - E0304: in an arm whose bindings borrow from the scrutinee, the
//!   scrutinee's place can't be moved, assigned or borrowed `&mut` (nor
//!   borrowed `&`, if the bindings are `&mut`).
//!
//! Places are compared as *paths*: a root variable and a list of field
//! and deref steps. Two paths overlap when one is a prefix of the other.

use ferro_diag::{Diagnostic, Span};
use ferro_syntax::Symbol;
use ferro_syntax::ast::*;

use crate::check::Checker;
use crate::{Builtin, LocalId, MethodRes, Res, TyKind};

/// One step from a place to a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Field(Symbol),
    Index(u32),
    Deref,
}

/// A place: a variable and the steps from it. `p.a.0` and `r.x` (through
/// `r: &P`, so really `(*r).x`) are paths; `f().x` is not.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Path {
    root: LocalId,
    steps: Vec<Step>,
}

impl Path {
    /// Whether one path is a prefix of the other: then a change to one is
    /// a change to (part of) the other.
    fn overlaps(&self, other: &Path) -> bool {
        self.root == other.root
            && (self.steps.starts_with(&other.steps) || other.steps.starts_with(&self.steps))
    }

    fn deref(mut self, levels: usize) -> Path {
        self.steps.extend(std::iter::repeat_n(Step::Deref, levels));
        self
    }
}

/// What an expression does with a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    /// Copies the value out.
    Read,
    /// Moves the value out.
    Move,
    /// Assigns to it (`=` or `op=`).
    Assign,
    /// Borrows it with `&`: an explicit `&`, an auto-ref'd `&self`
    /// receiver, a `print` argument, or passing a `&` reference to it.
    Shared,
    /// Borrows it with `&mut`: an explicit `&mut`, an auto-ref'd
    /// `&mut self` receiver, or passing a `&mut` reference to it.
    Mut,
}

impl Access {
    fn is_borrow(self) -> bool {
        matches!(self, Access::Shared | Access::Mut)
    }

    /// Whether the two accesses may not happen to overlapping places in
    /// the same call: `&mut` excludes everything, `&` excludes changes.
    fn conflicts(self, other: Access) -> bool {
        use Access::*;
        matches!(
            (self, other),
            (Mut, _) | (_, Mut) | (Shared, Move | Assign) | (Move | Assign, Shared)
        )
    }
}

/// One access to a place inside an expression.
struct Use {
    path: Path,
    access: Access,
    span: Span,
    /// The place as written, for messages: `p.x`, `*r`.
    text: String,
    /// Whether this is a borrow that the argument passes to the call, so
    /// it lasts until the call returns. Other accesses happen while the
    /// argument is evaluated: a borrow inside a nested call ends with
    /// that call, since no call returns a reference.
    lasting: bool,
    /// For an auto-ref'd receiver, the method's name.
    receiver: Option<Symbol>,
}

impl Checker<'_> {
    /// Reports conflicting borrows within one call (E0303) and changes to
    /// a place while a match binding borrows it (E0304).
    pub(crate) fn check_aliasing(&mut self, body: &Block) {
        let mut errors = vec![];
        AliasCheck {
            cx: self,
            errors: &mut errors,
        }
        .block(body);
        // An access inside nested arms can conflict with each of them;
        // report it once.
        let mut seen = vec![];
        for d in errors {
            let key = (d.code, d.primary_span());
            if !seen.contains(&key) {
                seen.push(key);
                self.err(d);
            }
        }
    }

    /// The path of the place expression `e`, if it names part of a
    /// variable. Field access goes through any references on the way.
    fn path_of(&self, e: ExprId) -> Option<Path> {
        match &self.m.expr(e).kind {
            ExprKind::Name(_) => match self.t.res.get(&e) {
                Some(Res::Local(l)) => Some(Path {
                    root: *l,
                    steps: vec![],
                }),
                _ => None,
            },
            ExprKind::Field(base, name) if !self.t.variant.contains_key(&e) => {
                let mut path = self.auto_deref_path(*base)?;
                path.steps.push(Step::Field(name.sym));
                Some(path)
            }
            ExprKind::TupleField(base, i, _) => {
                let mut path = self.auto_deref_path(*base)?;
                path.steps.push(Step::Index(*i));
                Some(path)
            }
            ExprKind::Deref(base) => Some(self.path_of(*base)?.deref(1)),
            _ => None,
        }
    }

    /// The path of the place `e` with every reference on it followed: the
    /// place that a field access or a method receiver really uses.
    fn auto_deref_path(&self, e: ExprId) -> Option<Path> {
        Some(self.path_of(e)?.deref(self.ref_levels(e)))
    }

    /// How many references the type of `e` goes through.
    fn ref_levels(&self, e: ExprId) -> usize {
        let mut ty = self.t.ty(e);
        let mut n = 0;
        while let Some((inner, _)) = self.t.tcx.pointee(ty) {
            ty = inner;
            n += 1;
        }
        n
    }

    /// The first binding of `pat` that holds a reference, if any.
    fn ref_binding(&self, pat: PatId) -> Option<PatId> {
        match &self.m.pat(pat).kind {
            PatKind::Binding(_) => {
                let local = self.t.pat_local.get(&pat)?;
                matches!(self.t.tcx.kind(self.t.local(*local).ty), TyKind::Ref(..)).then_some(pat)
            }
            PatKind::Tuple(subs) | PatKind::Or(subs) => {
                subs.iter().find_map(|&s| self.ref_binding(s))
            }
            PatKind::Variant { args, .. } => {
                args.iter().flatten().find_map(|&s| self.ref_binding(s))
            }
            PatKind::Struct { fields, .. } => fields.iter().find_map(|f| self.ref_binding(f.pat)),
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range(..) => None,
        }
    }
}

/// Collects the places an expression accesses, and how. Mirrors the
/// consuming positions of the move check: a place in a consuming
/// position is read if Copy and moved if not.
struct Uses<'c, 'a> {
    cx: &'c Checker<'a>,
    out: Vec<Use>,
    /// Whether the value being visited is the argument's value, so that
    /// a borrow made here is passed to the call. False inside operands,
    /// nested calls, conditions and statements.
    lasting: bool,
}

impl<'c, 'a> Uses<'c, 'a> {
    fn new(cx: &'c Checker<'a>) -> Self {
        Uses {
            cx,
            out: vec![],
            lasting: true,
        }
    }

    fn push(&mut self, path: Path, access: Access, span: Span, text: String) {
        self.out.push(Use {
            path,
            access,
            span,
            text,
            lasting: self.lasting && access.is_borrow(),
            receiver: None,
        });
    }

    /// Runs `f` on parts of an expression whose borrows end before the
    /// expression's value is ready.
    fn transient(&mut self, f: impl FnOnce(&mut Self)) {
        let lasting = std::mem::replace(&mut self.lasting, false);
        f(self);
        self.lasting = lasting;
    }

    /// The value of `e` is used. A place is read (or moved, if it isn't
    /// Copy); a place holding a reference lends what it points to, with
    /// the reference's mutability.
    fn value(&mut self, e: ExprId) {
        let ty = self.cx.t.ty(e);
        if let Some((_, mutable)) = self.cx.t.tcx.pointee(ty)
            && let Some(path) = self.cx.path_of(e)
        {
            let access = if mutable { Access::Mut } else { Access::Shared };
            let text = format!("*{}", self.cx.place_text(e));
            self.push(path.deref(1), access, self.cx.span(e), text);
            return;
        }
        let access = if self.cx.t.tcx.is_copy(ty) {
            Access::Read
        } else {
            Access::Move
        };
        self.place(e, access);
    }

    /// `e` is accessed as a place with `access`; if it isn't a path, its
    /// parts are visited instead.
    fn place(&mut self, e: ExprId, access: Access) {
        self.place_at(e, access, self.cx.span(e));
    }

    /// Like `place`, but reports the access at `span`: for `&x`, the
    /// whole borrow expression.
    fn place_at(&mut self, e: ExprId, access: Access, span: Span) {
        match self.cx.path_of(e) {
            Some(path) => {
                let text = self.cx.place_text(e);
                self.push(path, access, span, text);
            }
            None => self.parts(e),
        }
    }

    /// The receiver of method `method`, which borrows `self`: auto-ref
    /// borrows the place behind every reference on `recv`.
    fn receiver(&mut self, recv: ExprId, access: Access, method: Symbol) {
        let Some(path) = self.cx.path_of(recv) else {
            self.parts(recv);
            return;
        };
        let levels = self.cx.ref_levels(recv);
        let text = self.cx.place_text(recv);
        let text = if levels > 0 { format!("*{text}") } else { text };
        self.push(path.deref(levels), access, self.cx.span(recv), text);
        if let Some(u) = self.out.last_mut() {
            u.receiver = Some(method);
        }
    }

    /// The scrutinee of `match`, `if let`, `while let` or a destructuring
    /// `let`. `&x` and `&mut x` borrow `x`; a reference lends its pointee;
    /// a place is moved if some pattern binds part of it by value, and
    /// otherwise only inspected.
    fn scrutinee(&mut self, scrut: ExprId, pats: &[PatId]) {
        if let ExprKind::Ref(mutable, a) = self.cx.m.expr(scrut).kind {
            let access = if mutable { Access::Mut } else { Access::Shared };
            self.place_at(a, access, self.cx.span(scrut));
        } else if self.cx.t.tcx.pointee(self.cx.t.ty(scrut)).is_some() {
            self.value(scrut);
        } else if pats
            .iter()
            .any(|p| self.cx.t.moving_binding(self.cx.m, *p).is_some())
        {
            self.place(scrut, Access::Move);
        } else {
            self.place(scrut, Access::Read);
        }
    }

    /// A block: its statements are transient; its tail is its value.
    fn block(&mut self, b: &Block) {
        self.transient(|u| {
            for stmt in &b.stmts {
                match stmt {
                    Stmt::Let { pat, init, .. } => {
                        if matches!(u.cx.m.pat(*pat).kind, PatKind::Binding(_)) {
                            u.value(*init);
                        } else {
                            u.scrutinee(*init, &[*pat]);
                        }
                    }
                    Stmt::Expr(e) => u.value(*e),
                }
            }
        });
        if let Some(tail) = b.tail {
            self.value(tail);
        }
    }

    /// Visits the parts of `e`, which is not a path. Only the borrows
    /// that can become `e`'s value (in `&x`, a block tail, a branch or an
    /// arm) keep `lasting`; everything else is used up on the way.
    fn parts(&mut self, e: ExprId) {
        match &self.cx.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::Error => {}
            ExprKind::Ref(mutable, a) => {
                let access = if *mutable {
                    Access::Mut
                } else {
                    Access::Shared
                };
                self.place_at(*a, access, self.cx.span(e));
            }
            ExprKind::Deref(a) | ExprKind::Field(a, _) | ExprKind::TupleField(a, _, _) => {
                self.transient(|u| u.place(*a, Access::Read))
            }
            ExprKind::Unary(_, a) => self.transient(|u| u.value(*a)),
            ExprKind::Binary(_, a, b) => self.transient(|u| {
                u.value(*a);
                u.value(*b);
            }),
            ExprKind::Assign(_, lhs, rhs) => self.transient(|u| {
                u.value(*rhs);
                u.place(*lhs, Access::Assign);
            }),
            ExprKind::Call(callee, args) => {
                let prints = self.cx.prints(e, *callee);
                self.transient(|u| {
                    for &a in args {
                        if prints {
                            u.place(a, Access::Shared);
                        } else {
                            u.value(a);
                        }
                    }
                });
            }
            ExprKind::MethodCall(recv, _, args) => self.transient(|u| {
                u.method_receiver(e, *recv);
                for &a in args {
                    u.value(a);
                }
            }),
            ExprKind::Tuple(elems) => self.transient(|u| {
                for &el in elems {
                    u.value(el);
                }
            }),
            ExprKind::StructLit(_, fields) => self.transient(|u| {
                for f in fields {
                    u.value(f.value);
                }
            }),
            ExprKind::If(cond, then, els) => {
                self.transient(|u| u.value(*cond));
                self.block(then);
                if let Some(els) = els {
                    self.value(*els);
                }
            }
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.scrutinee(*scrut, &[*pat]);
                self.block(then);
                if let Some(els) = els {
                    self.value(*els);
                }
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                self.scrutinee(*scrut, &[*pat]);
                self.transient(|u| u.block(body));
            }
            ExprKind::Match(scrut, arms) => {
                let pats: Vec<PatId> = arms.iter().map(|a| a.pat).collect();
                self.scrutinee(*scrut, &pats);
                for arm in arms {
                    if let Some(g) = arm.guard {
                        self.transient(|u| u.value(g));
                    }
                    self.value(arm.body);
                }
            }
            ExprKind::While(cond, body) => self.transient(|u| {
                u.value(*cond);
                u.block(body);
            }),
            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.value(*v);
                }
            }
        }
    }

    /// The receiver of the method call `call`, as the method takes it.
    fn method_receiver(&mut self, call: ExprId, recv: ExprId) {
        let ExprKind::MethodCall(_, name, _) = &self.cx.m.expr(call).kind else {
            unreachable!("method_receiver is called on method calls")
        };
        let name = name.sym;
        match self.cx.t.method.get(&call).copied() {
            Some(MethodRes::Method(id)) => match self.cx.t.fn_info(id).receiver {
                Some(ReceiverKind::Ref) => self.receiver(recv, Access::Shared, name),
                Some(ReceiverKind::RefMut) => self.receiver(recv, Access::Mut, name),
                _ => self.value(recv),
            },
            Some(MethodRes::Clone) => self.receiver(recv, Access::Shared, name),
            Some(MethodRes::Cast(_)) => self.value(recv),
            // The receiver is a type name.
            Some(MethodRes::Assoc(_)) | None => {}
        }
    }
}

impl Checker<'_> {
    /// Whether the call `e` (with callee `callee`) is to `print`,
    /// `println` or `eprintln`, whose arguments are only borrowed.
    fn prints(&self, e: ExprId, callee: ExprId) -> bool {
        !self.t.variant.contains_key(&e)
            && matches!(
                self.t.res.get(&callee),
                Some(Res::Builtin(
                    Builtin::Print | Builtin::Println | Builtin::Eprintln
                ))
            )
    }
}

/// A place that the bindings of a match arm borrow from.
struct Held {
    path: Path,
    mutable: bool,
    /// The scrutinee's place as written: `p`, `*r`.
    text: String,
    /// The binding that holds the borrow, and its name.
    binding: Span,
    binding_name: String,
    /// `match`, `if let` or `while let`.
    construct: &'static str,
}

/// Visits every expression of a body, checking each call (E0303) and
/// each arm that borrows its scrutinee (E0304).
struct AliasCheck<'c, 'a> {
    cx: &'c Checker<'a>,
    errors: &'c mut Vec<Diagnostic>,
}

impl AliasCheck<'_, '_> {
    fn block(&mut self, b: &Block) {
        for stmt in &b.stmts {
            match stmt {
                Stmt::Let { init, .. } => self.expr(*init),
                Stmt::Expr(e) => self.expr(*e),
            }
        }
        if let Some(tail) = b.tail {
            self.expr(tail);
        }
    }

    fn expr(&mut self, e: ExprId) {
        match &self.cx.m.expr(e).kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Name(_)
            | ExprKind::Continue
            | ExprKind::Error => {}
            ExprKind::Ref(_, a)
            | ExprKind::Deref(a)
            | ExprKind::Field(a, _)
            | ExprKind::TupleField(a, _, _)
            | ExprKind::Unary(_, a) => self.expr(*a),
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) => {
                self.expr(*a);
                self.expr(*b);
            }
            ExprKind::Call(callee, args) => {
                self.call(e, *callee, args);
                for &a in args {
                    self.expr(a);
                }
            }
            ExprKind::MethodCall(recv, _, args) => {
                self.method_call(e, *recv, args);
                self.expr(*recv);
                for &a in args {
                    self.expr(a);
                }
            }
            ExprKind::Tuple(elems) => {
                for &el in elems {
                    self.expr(el);
                }
            }
            ExprKind::StructLit(_, fields) => {
                for f in fields {
                    self.expr(f.value);
                }
            }
            ExprKind::If(cond, then, els) => {
                self.expr(*cond);
                self.block(then);
                if let Some(els) = els {
                    self.expr(*els);
                }
            }
            ExprKind::IfLet(pat, scrut, then, els) => {
                self.expr(*scrut);
                if let Some(held) = self.held(*scrut, *pat, "if let") {
                    let mut uses = Uses::new(self.cx);
                    uses.block(then);
                    self.check_arm(&held, uses.out);
                }
                self.block(then);
                if let Some(els) = els {
                    self.expr(*els);
                }
            }
            ExprKind::WhileLet(pat, scrut, body) => {
                self.expr(*scrut);
                if let Some(held) = self.held(*scrut, *pat, "while let") {
                    let mut uses = Uses::new(self.cx);
                    uses.block(body);
                    self.check_arm(&held, uses.out);
                }
                self.block(body);
            }
            ExprKind::Match(scrut, arms) => {
                self.expr(*scrut);
                for arm in arms {
                    if let Some(held) = self.held(*scrut, arm.pat, "match") {
                        let mut uses = Uses::new(self.cx);
                        if let Some(g) = arm.guard {
                            uses.value(g);
                        }
                        uses.value(arm.body);
                        self.check_arm(&held, uses.out);
                    }
                    if let Some(g) = arm.guard {
                        self.expr(g);
                    }
                    self.expr(arm.body);
                }
            }
            ExprKind::While(cond, body) => {
                self.expr(*cond);
                self.block(body);
            }
            ExprKind::Loop(b) | ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) | ExprKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(*v);
                }
            }
        }
    }

    // ----- E0303 ---------------------------------------------------------

    fn call(&mut self, e: ExprId, callee: ExprId, args: &[ExprId]) {
        let is_call = !self.cx.t.variant.contains_key(&e)
            && matches!(
                self.cx.t.res.get(&callee),
                Some(Res::Fn(_) | Res::Builtin(_))
            );
        if !is_call {
            return;
        }
        let prints = self.cx.prints(e, callee);
        let per_arg = args
            .iter()
            .map(|&a| {
                let mut uses = Uses::new(self.cx);
                if prints {
                    uses.place(a, Access::Shared);
                } else {
                    uses.value(a);
                }
                uses.out
            })
            .collect();
        let name = self.cx.place_text(callee);
        self.check_call(&name, per_arg);
    }

    fn method_call(&mut self, e: ExprId, recv: ExprId, args: &[ExprId]) {
        let mut per_arg = vec![];
        match self.cx.t.method.get(&e).copied() {
            Some(MethodRes::Method(_)) => {
                // The receiver is the first argument.
                let mut uses = Uses::new(self.cx);
                uses.method_receiver(e, recv);
                per_arg.push(uses.out);
            }
            Some(MethodRes::Assoc(_)) => {}
            // Casts and `.clone()` take no arguments, and variant
            // constructors only move theirs.
            _ => return,
        }
        for &a in args {
            let mut uses = Uses::new(self.cx);
            uses.value(a);
            per_arg.push(uses.out);
        }
        let ExprKind::MethodCall(_, name, _) = &self.cx.m.expr(e).kind else {
            unreachable!("method_call is called on method calls")
        };
        let cx = self.cx;
        self.check_call(cx.name(name.sym), per_arg);
    }

    /// Reports the first pair of conflicting accesses made by different
    /// arguments of `callee`, which are evaluated in order.
    fn check_call(&mut self, callee: &str, per_arg: Vec<Vec<Use>>) {
        for (j, later) in per_arg.iter().enumerate() {
            for earlier in &per_arg[..j] {
                for b in later {
                    for a in earlier {
                        if a.path.overlaps(&b.path) && call_conflicts(a, b) {
                            self.errors.push(call_conflict(callee, a, b));
                            return;
                        }
                    }
                }
            }
        }
    }

    // ----- E0304 ---------------------------------------------------------

    /// The place that the bindings of an arm with pattern `pat` borrow
    /// from, if the scrutinee is a reference to a place and the pattern
    /// binds a reference.
    fn held(&self, scrut: ExprId, pat: PatId, construct: &'static str) -> Option<Held> {
        let binding = self.cx.ref_binding(pat)?;
        let (path, mutable, text) = match self.cx.m.expr(scrut).kind {
            ExprKind::Ref(mutable, a) => (self.cx.path_of(a)?, mutable, self.cx.place_text(a)),
            _ => {
                let (_, mutable) = self.cx.t.tcx.pointee(self.cx.t.ty(scrut))?;
                let path = self.cx.path_of(scrut)?.deref(1);
                (path, mutable, format!("*{}", self.cx.place_text(scrut)))
            }
        };
        let binding_name = match &self.cx.m.pat(binding).kind {
            PatKind::Binding(name) => self.cx.name(name.sym).to_string(),
            _ => unreachable!("ref_binding returns bindings"),
        };
        Some(Held {
            path,
            mutable,
            text,
            binding: self.cx.m.pat(binding).span,
            binding_name,
            construct,
        })
    }

    /// E0304 for each access in an arm that would change, move or
    /// (for a `&mut` borrow) borrow the place its bindings borrow from.
    fn check_arm(&mut self, held: &Held, uses: Vec<Use>) {
        for u in uses {
            let conflict = match u.access {
                Access::Move | Access::Assign | Access::Mut => true,
                Access::Shared => held.mutable,
                Access::Read => false,
            };
            if conflict && u.path.overlaps(&held.path) {
                let d = arm_conflict(held, &u);
                self.errors.push(d);
            }
        }
    }
}

/// Whether `a`, made by an earlier argument, conflicts with `b`, made by
/// a later one, given that their places overlap.
///
/// A lasting borrow is live from when its argument is evaluated until the
/// call returns, so it conflicts with what the later arguments do: `&mut`
/// with any use, `&` with a change. Before it starts, only a move matters:
/// the borrow would see a moved value. An auto-ref'd `&mut self` receiver
/// is like Rust's two-phase borrow: it is only reserved while the other
/// arguments are evaluated, so they may still read the receiver
/// (`p.set(p.x + 1)`), as long as they don't pass it on.
fn call_conflicts(a: &Use, b: &Use) -> bool {
    use Access::*;
    match (a.lasting, b.lasting) {
        (true, true) => a.access.conflicts(b.access),
        (true, false) if a.receiver.is_some() && a.access == Mut => {
            matches!(b.access, Mut | Move | Assign)
        }
        (true, false) => a.access.conflicts(b.access),
        (false, true) => a.access == Move,
        (false, false) => false,
    }
}

fn kind(access: Access) -> &'static str {
    if access == Access::Mut {
        "mutable"
    } else {
        "shared"
    }
}

/// E0303 for the conflicting accesses `a` and `b` (in argument order) in
/// a call to `callee`. The primary label is on the later one, `b`.
fn call_conflict(callee: &str, a: &Use, b: &Use) -> Diagnostic {
    let (at, bt) = (&a.text, &b.text);
    let same_call = "in the same call";
    let (msg, label) = match (a.access, b.access) {
        (Access::Move, _) => (
            format!("cannot borrow `{bt}` after `{at}` is moved {same_call}"),
            format!("{} borrow here, after the move", kind(b.access)),
        ),
        (Access::Mut, Access::Mut) => (
            format!("cannot borrow `{bt}` as mutable more than once {same_call}"),
            "second mutable borrow here".to_string(),
        ),
        (_, Access::Mut | Access::Shared) => (
            format!(
                "cannot borrow `{bt}` as {} because it is also borrowed as {} {same_call}",
                kind(b.access),
                kind(a.access)
            ),
            format!("{} borrow here", kind(b.access)),
        ),
        (_, Access::Read) => (
            format!("cannot use `{bt}` because it is borrowed as mutable {same_call}"),
            format!("`{bt}` is read here"),
        ),
        (_, Access::Move) => (
            format!("cannot move out of `{bt}` because it is borrowed {same_call}"),
            format!("`{bt}` is moved here"),
        ),
        (_, Access::Assign) => (
            format!("cannot assign to `{bt}` because it is borrowed {same_call}"),
            format!("`{bt}` is assigned here"),
        ),
    };
    let first_label = match (a.access, a.receiver) {
        (Access::Move, _) => format!("`{at}` is moved here"),
        (_, Some(_)) => format!("`{callee}` borrows `{at}` as {} for `self`", kind(a.access)),
        (Access::Mut, None) if b.access == Access::Mut && at == bt => {
            "first mutable borrow here".to_string()
        }
        _ => format!("{} borrow of `{at}` here", kind(a.access)),
    };
    let d = Diagnostic::error("E0303", msg)
        .primary(b.span, label)
        .secondary(a.span, first_label)
        .note(format!(
            "the borrows passed to `{callee}` last until it returns"
        ));
    match call_hint(a, b) {
        Some(h) => d.hint(h),
        None => d,
    }
}

/// The hint for an E0303 conflict, if there is a mechanical fix.
fn call_hint(a: &Use, b: &Use) -> Option<String> {
    let (at, bt) = (&a.text, &b.text);
    // `.clone()` sees through references: `*r` is copied as `r.clone()`.
    let copy = |t: &str| format!("{}.clone()", t.strip_prefix('*').unwrap_or(t));
    match (a.access, b.access) {
        (Access::Move, _) => Some(format!("move a copy instead: `{}`", copy(at))),
        (Access::Mut, Access::Mut) if a.receiver.is_some() => None,
        (Access::Mut, Access::Mut) if a.path == b.path => at
            .strip_prefix('*')
            .map(|r| format!("`{r}` is a `&mut` reference: it can be passed only once per call")),
        (Access::Mut, Access::Mut) => Some(
            "borrows of different fields don't overlap: borrow only the fields the call needs"
                .to_string(),
        ),
        (_, Access::Read) => Some(format!(
            "copy the value into a variable before the call: `let v = {bt}`"
        )),
        (_, Access::Move) => Some(format!("pass a copy instead: `{}`", copy(bt))),
        (_, Access::Assign) => Some(format!(
            "assign to `{bt}` before the call, not inside an argument"
        )),
        (Access::Shared, Access::Mut) => Some(format!(
            "if the call needs the old value too, pass a copy: `&{}`",
            copy(at)
        )),
        (Access::Mut, Access::Shared) => Some(format!(
            "if the call needs the old value too, pass a copy: `&{}`",
            copy(bt)
        )),
        _ => None,
    }
}

/// E0304 for the access `u` inside an arm that borrows `held`.
fn arm_conflict(held: &Held, u: &Use) -> Diagnostic {
    let (ut, b, c) = (&u.text, &held.binding_name, held.construct);
    let (msg, label) = match u.access {
        Access::Move => (
            format!("cannot move out of `{ut}` while `{b}` borrows it"),
            format!("`{ut}` is moved here"),
        ),
        Access::Assign => (
            format!("cannot assign to `{ut}` while `{b}` borrows it"),
            format!("`{ut}` is assigned here"),
        ),
        Access::Mut => (
            format!("cannot borrow `{ut}` as mutable while `{b}` borrows it"),
            "mutable borrow here".to_string(),
        ),
        Access::Shared | Access::Read => (
            format!("cannot borrow `{ut}` while `{b}` borrows it as mutable"),
            "shared borrow here".to_string(),
        ),
    };
    let label = match u.receiver {
        Some(_) => format!("{label}, for `self`"),
        None => label,
    };
    let scope = match c {
        "match" => "the arm",
        "if let" => "the block",
        _ => "the loop body",
    };
    let how = if held.mutable {
        "mutably borrows"
    } else {
        "borrows"
    };
    let borrows = format!("`{b}` {how} from `{}` until the end of {scope}", held.text);
    let hint = match u.access {
        Access::Move if held.mutable => format!("move it after the `{c}`"),
        Access::Move => format!(
            "move it after the `{c}`, or move a copy: `{}.clone()`",
            ut.strip_prefix('*').unwrap_or(ut)
        ),
        Access::Mut | Access::Assign if held.mutable => {
            format!("change it through the bindings, or after the `{c}`")
        }
        Access::Mut | Access::Assign => format!(
            "do this after the `{c}`, or match on a `&mut` reference and change the value through the bindings"
        ),
        Access::Shared | Access::Read => {
            format!("read it through the bindings, or after the `{c}`")
        }
    };
    Diagnostic::error("E0304", msg)
        .primary(u.span, label)
        .secondary(held.binding, borrows)
        .note(format!(
            "matching on a reference makes the bindings borrow from `{}`",
            held.text
        ))
        .hint(hint)
}
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `alias_errors.fe`, `aliasing_ok.fe`, the existing `match_coverage.fe` and `receiver_order.fe` (which a check without borrow timing would reject), and the sema tests `conflicting_borrows_in_a_call` and `match_bindings_keep_their_place_borrowed`.

- [ ] **Step 5: Update the language documentation**

Add the "Aliasing" section (E0303 within one call, E0304 while a match binding borrows) to chapter 10, and E0303/E0304 to the errors chapter and the README.

Modify `docs/language/10-ownership.md`:

````diff
diff --git a/docs/language/10-ownership.md b/docs/language/10-ownership.md
index 75b48b3..8b45d0b 100644
--- a/docs/language/10-ownership.md
+++ b/docs/language/10-ownership.md
@@ -2,7 +2,7 @@
 
 Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call or `match` that made it.
 
-This chapter is being written together with the feature. Moves, `.clone()` and references work today. The aliasing rules, `Box` and drops are *planned* (Plan 3; see [below](#still-to-come-planned)).
+This chapter is being written together with the feature. Moves, `.clone()`, references and the aliasing rules work today. `Box` and drops are *planned* (Plan 3; see [below](#still-to-come-planned)).
 
 ## Moves
 
@@ -251,9 +251,82 @@ if let Circle(c, _) = &s {
 
 The same happens when the value matched is already a reference, such as a `&self` receiver or a `&T` parameter. See [Matching through references](09-pattern-matching.md#matching-through-references) in chapter 9.
 
+## Aliasing
+
+A `&mut` reference is the only way to reach its place while it exists, and the place behind a `&` reference doesn't change while it exists. These are Rust's borrowing rules. Since references in Ferro live only for one call or one `match` arm, the compiler checks them without lifetimes, in two places.
+
+Two places *overlap* when one is part of the other: `p` and `p.x` overlap, `p.x` and `p.y` don't, and `r.x` (with `r: &Point`) is part of `*r`. A reference passed as an argument borrows what it points to, with its own mutability.
+
+### Within one call (E0303)
+
+The borrows that a call's arguments pass to it last until the call returns. While they last, the other arguments of the same call may not conflict with them:
+
+- a place borrowed `&mut` can't be used by another argument at all: not borrowed again, read, moved or assigned;
+- a place borrowed `&` can be borrowed `&` again and read, but not borrowed `&mut`, moved or assigned.
+
+```ferro
+fn swap(a: &mut int, b: &mut int) { ... }
+fn show(p: &Point, n: int) { ... }
+fn grow(p: &mut Point, n: int) { ... }
+
+var p = Point { x: 1, y: 2 }
+swap(&mut p.x, &mut p.y)       // fine: different fields
+show(&p, p.x)                  // fine: reading next to a `&` borrow
+swap(&mut p.x, &mut p.x)       // error[E0303]: `p.x` borrowed as mutable twice
+grow(&mut p, p.x)              // error[E0303]: `p.x` is read while `p` is borrowed `&mut`
+```
+
+This covers functions, methods, associated functions and built-ins:
+
+- **Receivers.** A method's `self` is its first argument, so `a.absorb(&mut a)` and `a.take_from(&a)` (with `&mut self`) are E0303. The other arguments may still read the receiver, because they are evaluated before the method borrows it: `p.set_x(p.x + 1)` is fine.
+- **`&mut` parameters.** Passing the same `&mut` reference twice is E0303: `swap(r, r)`.
+- **Printing.** `print`, `println` and `eprintln` borrow their arguments, so `println("{:?} {}", p, { p = q; 1 })` is E0303: `p` would be printed after it changed.
+- **Nested calls.** A borrow made inside a nested call ends when that call returns, because no function returns a reference. `add(bump(&mut n), &mut n)` is fine: `bump` is done with `n` before the second argument borrows it. Order matters the other way round: in `add(&mut n, bump(&mut n))`, the first borrow is still live when `bump` runs.
+
+To fix an E0303, copy the value you need into a variable before the call, borrow only the fields the call needs, or pass a `.clone()`.
+
+### While a match binding borrows (E0304)
+
+Matching on a reference makes the pattern's bindings borrow from the matched place: in `match &mut t { Node(l, _) => ... }`, `l` is a reference into `t`. For the rest of the arm (its guard and its body), the matched place stays borrowed:
+
+- you can't move it, assign to it or borrow it `&mut`, which includes calling a `&mut self` method on it and passing on the `&mut` reference you matched on;
+- if the bindings are `&mut` references, you can't borrow it `&` either, which includes printing it.
+
+```ferro
+type Tree enum {
+    Node(left: Point, right: Point)
+    Leaf
+}
+
+fn prune(t: &mut Tree) {
+    match t {
+        Node(l, _) => {
+            *t = Tree.Leaf     // error[E0304]: `l` still borrows from `*t`
+            l.x += 1
+        }
+        Leaf => {}
+    }
+}
+```
+
+Change the value through the bindings instead, or after the `match`. Once the arm ends, the place is free again:
+
+```ferro
+var t = Tree.Node(Point { x: 1, y: 2 }, Point { x: 3, y: 4 })
+match &mut t {
+    Node(l, r) => {
+        l.x = 100              // fine: through the bindings
+        r.y += l.x
+    }
+    Leaf => {}
+}
+t = Tree.Leaf                  // fine: the arm is over
+```
+
+The check is conservative: the whole matched place is borrowed, not just the part a binding points to. Arms whose bindings are all copies (scalar fields) don't borrow anything, so they may change the matched place. With `&` bindings, reading the matched place, borrowing it `&` again and printing it are all fine.
+
 ## Still to come (*planned*)
 
 The rest of Plan 3 adds:
 
-- **Aliasing rules.** Within one call, a place borrowed with `&mut` can't be used by any other argument. While a `match` binding borrows a place, that place can't be changed.
 - **`Box[T]`** for heap allocation and recursive types, with deterministic **drops** that free memory at the end of a scope.
````

Modify `docs/language/13-errors.md`:

```diff
diff --git a/docs/language/13-errors.md b/docs/language/13-errors.md
index 54515a6..307b77f 100644
--- a/docs/language/13-errors.md
+++ b/docs/language/13-errors.md
@@ -76,12 +76,14 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 |---|---|
 | E0301 | Using a value after it has been moved: read, borrowed, printed, matched, moved again, or a field of it assigned. Also reported when the move happens on only some paths (in one branch of an `if`, or in an earlier iteration of a loop). Assign the variable a new value first, or move a `.clone()` |
 | E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method) |
+| E0303 | Arguments of one call that borrow overlapping places in conflicting ways: a place borrowed `&mut` and also borrowed, read, moved or assigned by another argument (`swap(&mut a, &mut a)`, `grow(&mut p, p.x)`, `a.absorb(&mut a)`, the same `&mut` parameter passed twice), or a place borrowed `&` and also borrowed `&mut`, moved or assigned (`show(&p, p)`, `println("{} {}", n, { n = 2; 1 })`). Different fields don't overlap |
+| E0304 | Changing a place while the bindings of a `match`, `if let` or `while let` arm borrow from it: moving it, assigning to it, borrowing it `&mut` (also through a `&mut self` method or by passing the matched `&mut` reference on), or, when the bindings are `&mut`, borrowing or printing it. Change it through the bindings, or after the arm |
 | E0305 | Moving a struct or enum out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference, or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value |
 | E0306 | Moving a struct or enum out of a field of a value (`p.name`, `t.0`, `f().0`), including a `match`, `if let`, `while let` or `let` pattern on a field that binds a struct or enum by value. Copy the field with `.clone()`, take the whole value apart with a pattern, or match on `&p.name` |
 | E0307 | A `match` guard that moves a variable bound by its own arm, e.g. `Some(p) if consume(p)`. Borrow it in the guard instead |
 | E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |
 
-The aliasing errors arrive later in Plan 3. E0301 is reported by the borrow checker, which runs after type checking: it only appears once a program has no other errors.
+E0301 is reported by the borrow checker, which runs after type checking: it only appears once a program has no other errors.
 
 ## Patterns (E04xx)
 
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index 7c4ded0..fcbab66 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -38,7 +38,7 @@ $ ferro run fib.fe
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
 9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
-10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references
+10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references, aliasing rules
 11. Boxes (*planned*): `Box[T]`, recursive types, drops
 12. [The `ferro` tool](12-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 13. [Error reference](13-errors.md): every compiler error code and what it means
@@ -60,7 +60,8 @@ $ ferro run fib.fe
 | Exhaustiveness and unreachable-arm checking | Implemented |
 | References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references | Implemented |
 | Moves, use-after-move checks, `.clone()` | Implemented |
-| Aliasing checks, `Box`, drops | Planned (Plan 3) |
+| Aliasing checks | Implemented |
+| `Box`, drops | Planned (Plan 3) |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: aliasing rules (E0303 conflicting borrows in a call, E0304 borrowed by a match binding)"
```

---

### Task 4: `Box[T]` and deterministic drops: drop glue, scope-exit drops, drop elaboration with flags, deep clone

Adds `Box[T]` and spec §2.6.6: every owned value is dropped exactly once, at a point known at compile time.

- **Types:** `Box[T]` is `TyKind::Box(Ty)`, written with the generic syntax `Name[T, ...]`. Only `Box` takes arguments; bare `Box`, a wrong count, or arguments on another type are E0236. `Box` is a built-in name (`type Box` is E0212, `impl Box` E0230). E0229 no longer counts a `Box` edge, so recursive types work through boxes. `Box[&T]` and `Box.new(&x)` are E0310.
- **Expressions:** `Box.new(x)` allocates (the expected type flows into `x`), `Box.into_inner(b)` moves the contents out and frees the box. `*b` is a place: Copy contents are read, `*b = v` assigns (needs `var b` or `&mut`), and moving non-Copy contents out is E0306 (also a moving pattern on `*b`, or a by-value method on a box). Fields and methods auto-deref through boxes. Patterns don't look into boxes: match `*b` or `&*b`. `.clone()` on a box clones the box and its contents.
- **`needs_drop(ty)`:** a box, or a tuple, struct or enum containing one anywhere.
- **Lowering emits drops everywhere.** A scope stack (`ScopeKind::Vars` for blocks, params and arm bindings; `Temps` for a statement, tail, condition, guard, arm body or `&&`/`||` right side) emits `Drop` for every needs-drop local at every exit: block end in reverse order, end of temporary scope, `break`/`continue`/`return` (innermost first), each `while let` iteration and its failure edge. Assigning to an initialized needs-drop place drops the old value first. A moving pattern drops its *residue* (`_`, `..`, unbound fields) before `Consume`; each or-alternative gets its own. While a guard runs, the arm's bindings are suspended so an exit from the guard doesn't drop them.
- **Drop elaboration** (`ferro_borrowck::elaborate_drops`, after E0301) reuses `InitAnalysis`. A drop of a whole local is removed where the local is definitely uninitialized, kept where definitely initialized, and otherwise guarded by a new `bool` flag: false at entry (true for params), true after each whole assignment (for a call's destination, at the start of its target block, which the validator now requires to have one predecessor), false after each move, consume or drop (before the call, for moves into call arguments). Drops of projected places are kept as they are.
- **Codegen:** forward `typedef`s for every compound type, `Box[T]` as `T *`, and per type `ferro_new_<box>`, `ferro_unbox_<box>`, `ferro_drop_<ty>` (fields in declaration order, a `switch` on an enum's tag, a box's contents then `ferro_free`) and a deep `ferro_clone_<ty>`, with prototypes first so recursive glue can call itself. A flagged drop is `if (flag) ferro_drop_...(&p);`. `{:?}` of a box prints its contents.
- **Runtime:** `ferro_alloc` (panics "out of memory") and `ferro_free`; `ferro_panic` flushes and calls `_Exit(101)`, so a panic drops nothing and LeakSanitizer stays quiet.

**Files:**
- Create: `crates/ferro_borrowck/src/drops.rs`
- Modify: `crates/ferro_borrowck/src/init.rs`
- Modify: `crates/ferro_borrowck/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_codegen_c/src/types.rs`
- Modify: `crates/ferro_driver/src/lib.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/lower/pat.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_runtime/c/ferro_rt.c`
- Modify: `crates/ferro_runtime/c/ferro_rt.h`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/exhaust.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/own.rs`
- Modify: `crates/ferro_sema/src/own/alias.rs`
- Modify: `crates/ferro_sema/src/pat.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `crates/ferro_sema/src/ty.rs`
- Modify: `crates/ferro_syntax/src/ast.rs`
- Modify: `crates/ferro_syntax/src/dump.rs`
- Modify: `crates/ferro_syntax/src/parser.rs`
- Modify: `docs/language/05-printing-panics-and-overflow.md`
- Modify: `docs/language/07-structs-and-methods.md`
- Modify: `docs/language/08-enums.md`
- Modify: `docs/language/10-ownership.md`
- Create: `docs/language/11-boxes.md`
- Modify: `docs/language/13-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/box_errors.fe`
- Test: `tests/fail/box_moves.fe`
- Test: `tests/run/boxes.fe`
- Test: `tests/run/drops.fe`
- Test: `tests/run/drops_panic.fe`

**Interfaces:**
- Consumes: Task 2's `InitAnalysis`, `Effect`, `Consume` and `moving_binding`; Task 3's `alias.rs` paths (box derefs become `Step::Deref`).
- Produces:
  - AST: `TypeExprKind::Generic(Ident, Vec<TypeExpr>)`; parser `parse_type_args`.
  - `TyKind::Box(Ty)`; `TyCtx::{box_inner(Ty) -> Option<Ty>, deref_target(Ty) -> Option<Ty>, strip_refs(Ty) -> Ty, needs_drop(Ty) -> bool}`; `auto_deref` and `deref_mutability` look through boxes; `is_copy` is false for `Box`.
  - Sema: `MethodRes::{BoxNew, BoxInner}`; `Checker::{resolve_type_name(Symbol, Span) -> Ty, box_call(ExprId, Ident, &[ExprId], Option<Ty>) -> Ty, is_box_name(ExprId) -> bool}`, `check::is_builtin_type_name(&str) -> bool`.
  - FIR: `Rvalue::{BoxNew(Operand), BoxInner(Operand)}`, `StatementKind::Drop { place: Place, flag: Option<Local> }`; `Proj::Deref` applies to boxes in `project_ty`. The validator checks drops (type needs dropping, `bool` flag), `BoxInner` operands and `call_targets` (each call's target block has one predecessor).
  - Lowering: `ScopeKind::{Vars, Temps}`, `DropScope`, `FnLowerer::{push_scope(ScopeKind), register(Local, ScopeKind), pop_scope(Span), drop_scopes_from(depth, Span), drop_place(Place, Span), scoped_operand(ExprId) -> Operand, lower_scoped(&Place, ExprId), strip_refs_place_of(ExprId) -> Place}`; `lower/pat.rs`: `is_moving(PatId)`, `match_and_take(PatId, Place, Option<BlockId>)`, `take(&Place, &[Place], Span)`, `residue(PatId, &Place, &mut Vec<Place>)` (replacing `consume_if_moving`).
  - Borrowck: `Effect::Drop(Local)`; `ferro_borrowck::elaborate_drops(&mut FirModule)`; driver stage `drops`.
  - Codegen `types.rs`: `drop_fn`, `box_new_fn`, `box_inner_fn` (C names `ferro_drop_<ty>`, `ferro_new_ferro_box<id>`, `ferro_unbox_ferro_box<id>`).
  - Runtime: `void *ferro_alloc(size_t)`, `void ferro_free(void *)`.
  - Error codes: E0236; E0306 and E0310 extended to boxes.

- [ ] **Step 1: Write the failing tests**

Add the programs below. `drops.fe` is the drop-flag workout (conditional moves, moves and re-initialization in loops, `break`/`continue`/`return` holding boxes, reassignment, discarded temporaries, residue, guards that fail); its real assertion is the sanitized pass, which fails on any leak or double free. `drops_panic.fe` checks that a panic with live boxes exits with 101 and no leak report. E0301 after `Box.into_inner` lives in `box_moves.fe`, apart from the sema errors in `box_errors.fe`.

Create `tests/fail/box_errors.fe`:

```ferro
// Box misuse found by the type checker: wrong type arguments (E0236),
// moving out of a box (E0306), and boxes of references (E0310).
type Point struct { x: int, y: int }
type Shape enum { Circle(c: Point), Empty }

impl Point {
    fn into_x(self) -> int { self.x }
}

type Holder struct {
    a: Box // error: E0236 @ 11
    b: Box[int, int] // error: E0236 @ 12
    c: Point[int] // error: E0236 @ 13
    d: Box[&int] // error: E0310 @ 14
}

fn take(p: Point) {}

fn refs(r: &mut Box[Point], s: Box[(int, &Point)]) {} // error: E0310 @ 19

fn moves(b: Box[Point], s: Box[Shape], h: Box[Box[Point]]) {
    take(*b) // error: E0306 @ 22
    let p = *b // error: E0306 @ 23
    let x = b.into_x() // error: E0306 @ 24
    let inner = *h // error: E0306 @ 25
    match *s { // error: E0306 @ 26
        Circle(c) => take(c)
        Empty => {}
    }
}

fn main() {
    let b: Box[&int] = Box.new(1) // error: E0310 @ 33
    let n: int = *Box.new(2)
    let m = *n // error: E0219 @ 35
    let q = Box.into_inner(n) // error: E0202 @ 36
    let r = Box.make(1) // error: E0225 @ 37
}
```

Create `tests/fail/box_moves.fe`:

```ferro
// E0301 for boxes: a box moves like any other owned value, and
// `Box.into_inner` moves the box it opens.
fn take(b: Box[int]) {}

fn after_into_inner() {
    let b = Box.new(1)
    let n = Box.into_inner(b)
    println("{}", *b) // error: E0301 @ 8
}

fn after_move() {
    let b = Box.new(2)
    let c = b
    println("{:?}", b) // error: E0301 @ 14
}

fn in_loop() {
    let b = Box.new(3)
    while true {
        take(b) // error: E0301 @ 20
    }
}

fn main() {}
```

Create `tests/run/boxes.fe`:

```ferro
// Boxes: `Box.new`, `*b`, `Box.into_inner`, boxes inside other values,
// auto-deref, deep `.clone()`, `{:?}`, and recursive types.
type Point struct {
    x: int
    y: int
}

impl Point {
    fn sum(&self) -> int {
        self.x + self.y
    }

    fn shift(&mut self, d: int) {
        self.x += d
        self.y += d
    }
}

type Holder struct {
    label: char
    at: Box[Point]
}

type Slot enum {
    Full(value: Box[int])
    Empty
}

// A singly linked list and a binary tree, through boxes.
type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

fn range_list(lo: int, hi: int) -> List {
    if lo >= hi {
        return Nil
    }
    Cons(lo, Box.new(range_list(lo + 1, hi)))
}

fn sum_list(l: &List) -> int {
    match l {
        Cons(head, tail) => head + sum_list(&**tail)
        Nil => 0
    }
}

fn insert(t: Tree, v: int) -> Tree {
    match t {
        Leaf => Node(Box.new(Leaf), v, Box.new(Leaf))
        Node(l, x, r) => {
            if v < x {
                Node(Box.new(insert(Box.into_inner(l), v)), x, r)
            } else {
                Node(l, x, Box.new(insert(Box.into_inner(r), v)))
            }
        }
    }
}

impl Tree {
    // `l.sum()` calls `sum` on the tree inside the box `*l`.
    fn sum(&self) -> int {
        match self {
            Leaf => 0
            Node(l, v, r) => l.sum() + v + r.sum()
        }
    }

    fn depth(&self) -> int {
        match self {
            Leaf => 0
            Node(l, _, r) => {
                let (a, b) = (l.depth(), r.depth())
                if a > b { a + 1 } else { b + 1 }
            }
        }
    }
}

// Through a reference to a box.
fn bump(b: &mut Box[int]) {
    **b += 1
}

fn get_x(h: &Holder) -> int {
    h.at.x
}

// `h.at.clone()` is a new box; `(*h.at).clone()` a new point.
fn clone_at(h: &Holder) -> (Box[Point], Point) {
    (h.at.clone(), (*h.at).clone())
}

fn main() {
    // `*b` reads and writes the contents; `{}` and `{:?}` print them.
    var b = Box.new(41)
    *b += 1
    println("{} {:?}", b, b)
    bump(&mut b)
    println("{}", *b * 2)
    let small: Box[u8] = Box.new(200)
    println("{}", *small)

    // `Box.into_inner` takes the value out and frees the box.
    let n = Box.into_inner(b)
    println("unboxed {}", n)
    let p = Box.into_inner(Box.new(Point { x: 1, y: 2 }))
    println("{:?}", p)

    // Field access and method calls go through boxes and references.
    var bp = Box.new(Point { x: 3, y: 4 })
    bp.x = 10
    bp.shift(1)
    println("{} {} {:?}", bp.x, bp.sum(), bp)
    var bb = Box.new(Box.new(Point { x: 5, y: 5 }))
    bb.y = 6
    (**bb).x += 1
    println("{} {:?}", bb.sum(), bb)

    // Boxes inside structs, enums and tuples.
    var h = Holder { label: 'h', at: Box.new(Point { x: 7, y: 8 }) }
    h.at.y = 9
    h.at = Box.new(Point { x: 0, y: 1 })
    println("{:?} {}", h, get_x(&h))
    let slots = (Slot.Full(Box.new(3)), Slot.Empty, Box.new((1, 'a')))
    println("{:?}", slots)
    match &slots.0 {
        Full(v) => println("full {}", **v)
        Empty => println("empty")
    }
    let Holder { label, at } = h
    println("{} {:?}", label, at)

    // `.clone()` copies the contents: the copies change independently.
    var orig = Holder { label: 'o', at: Box.new(Point { x: 1, y: 1 }) }
    var copy = orig.clone()
    copy.at.x = 100
    orig.at.y = 50
    println("{:?} {:?}", orig, copy)
    let boxed = Box.new(Box.new(7))
    var deep = boxed.clone()
    **deep = 8
    println("{} {}", boxed, deep)
    println("{:?}", clone_at(&orig))

    // Recursive types.
    let l = range_list(1, 11)
    println("list sum {}", sum_list(&l))
    println("{:?}", range_list(0, 3))
    var t = Tree.Leaf
    var i = 0
    while i < 7 {
        t = insert(t, (i * 5) % 7)
        i += 1
    }
    println("tree sum {} depth {}", t.sum(), t.depth())
    let t2 = t.clone()
    println("{:?}", insert(t2, 10))
    println("{}", t.sum())
}

// expect:
// 42 42
// 86
// 200
// unboxed 43
// Point { x: 1, y: 2 }
// 11 16 Point { x: 11, y: 5 }
// 12 Point { x: 6, y: 6 }
// Holder { label: 'h', at: Point { x: 0, y: 1 } } 0
// (Full(3), Empty, (1, 'a'))
// full 3
// h Point { x: 0, y: 1 }
// Holder { label: 'o', at: Point { x: 1, y: 50 } } Holder { label: 'o', at: Point { x: 100, y: 1 } }
// 7 8
// (Point { x: 1, y: 50 }, Point { x: 1, y: 50 })
// list sum 55
// Cons(0, Cons(1, Cons(2, Nil)))
// tree sum 21 depth 5
// Node(Leaf, 0, Node(Node(Node(Leaf, 1, Node(Leaf, 2, Leaf)), 3, Node(Leaf, 4, Leaf)), 5, Node(Leaf, 6, Node(Leaf, 10, Leaf))))
// 21
```

Create `tests/run/drops.fe`:

```ferro
// Drops: every box is freed exactly once, whatever path the program
// takes. The sanitized test pass checks this with LeakSanitizer (no leaks)
// and AddressSanitizer (no double frees or uses after free).
type Pair struct {
    a: Box[int]
    b: Box[int]
}

type Shape enum {
    Circle(r: Box[int])
    Rect(w: Box[int], h: Box[int])
    Empty
}

type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

fn make(n: int) -> Box[int] {
    Box.new(n)
}

fn make_pair(n: int) -> (Box[int], int) {
    (Box.new(n), n * 2)
}

fn take(b: Box[int]) -> int {
    *b
}

fn list(n: int) -> List {
    var l = List.Nil
    var i = n
    while i > 0 {
        l = Cons(i, Box.new(l))
        i -= 1
    }
    l
}

// A value moved on one path only: its drop needs a flag.
fn conditional(c: bool) -> int {
    let a = make(1)
    let b = make(2)
    if c {
        take(a)
    } else {
        take(b) + 10
    }
}

// Moved in each iteration, then assigned again.
fn loop_reinit() -> int {
    var b = make(0)
    var i = 0
    var sum = 0
    while i < 5 {
        sum += take(b)
        b = make(i + 1)
        i += 1
    }
    sum + *b
}

// Moved and assigned again in some iterations only.
fn sometimes_moved() -> int {
    var b = make(100)
    var i = 0
    var sum = 0
    while i < 6 {
        if i % 3 == 0 {
            sum += take(b)
            b = make(i)
        } else {
            *b += 1
        }
        i += 1
    }
    sum + *b
}

// `continue`, `break` and `return` drop what their scopes hold.
fn early_exits(stop: int) -> int {
    let outer = make(1000)
    var i = 0
    var sum = 0
    loop {
        let inner = make(i)
        i += 1
        if i == 2 {
            continue
        }
        if i == stop {
            return *inner + *outer
        }
        if i > 4 {
            break
        }
        sum += *inner
    }
    sum
}

// `break` with a box: the box leaves the loop; the others are dropped.
fn find_big() -> Box[int] {
    var i = 0
    loop {
        let b = make(i * i)
        let spare = make(-1)
        if *b > 10 {
            break b
        }
        i += 1
    }
}

// Assigning a new value frees the old one, also through fields, boxes
// and references.
fn reassign() -> int {
    var b = make(1)
    b = make(2)
    b = b
    var p = Pair { a: make(3), b: make(4) }
    p.a = make(5)
    p = Pair { a: make(6), b: b }
    var bb = Box.new(make(7))
    *bb = make(8)
    set(&mut p.b, 9)
    *p.a + *p.b + **bb
}

fn set(slot: &mut Box[int], n: int) {
    *slot = make(n)
}

// Values that statements discard, and fields read from temporaries.
fn temporaries() -> int {
    make(1)
    let _ = make(2)
    let _ = make_pair(3)
    let x = make_pair(4).1
    let y = *make(5) + make_pair(6).1
    if *make(7) > 6 && *make(8) > 0 {
        x + y
    } else {
        0
    }
}

// Arms that move take the scrutinee apart; what `_` and `..` matched is
// dropped, and arms that don't move leave it to be dropped later.
fn arms(s: Shape) -> int {
    match s {
        Circle(r) => take(r)
        Rect(w, _) => take(w)
        Empty => 0
    }
}

fn arms_without_moves(s: Shape) -> int {
    match s {
        Empty => 0
        _ => 1
    }
}

fn alternatives(s: Shape) -> int {
    match s {
        Rect(_, x) | Circle(x) => take(x)
        Empty => 0
    }
}

fn rest_pattern(p: Pair, t: (Box[int], Box[int], int)) -> int {
    let Pair { a, .. } = p
    let (_, second, n) = t
    take(a) + take(second) + n
}

fn temporary_scrutinee(n: int) -> int {
    match make_pair(n) {
        (b, 8) => take(b)
        _ => 0
    }
}

// A guard that fails leaves the scrutinee whole: its bindings were only
// copies.
fn guarded(s: Shape) -> int {
    match s {
        Circle(r) if *r > 10 => take(r)
        Circle(r) => take(r) + 1000
        Rect(w, h) if *w == *h => take(w) + take(h)
        _ => -1
    }
}

// `while let` takes the list apart node by node.
fn drain(l: List) -> int {
    var cur = l
    var sum = 0
    while let Cons(v, rest) = cur {
        sum += v
        cur = Box.into_inner(rest)
    }
    sum
}

// A temporary scrutinee lives for one iteration: it is dropped when the
// pattern stops matching, and `break` drops the arm's binding.
fn countdown() -> int {
    var i = 3
    var sum = 0
    while let (b, 1..=100) = make_pair(i) {
        sum += take(b)
        i -= 1
    }
    i = 5
    while let (b, 2..=100) = make_pair(i) {
        if *b == 2 {
            break
        }
        sum += take(b) * 10
        i -= 1
    }
    sum
}

fn if_lets(s: Shape) -> int {
    if let Rect(w, h) = s {
        return take(w) * take(h)
    }
    if let Circle(r) = s {
        take(r)
    } else {
        0
    }
}

// Nested blocks: a block's value leaves it; its other locals are dropped.
fn nested() -> int {
    let x = {
        let a = make(1)
        let b = {
            let c = make(2)
            let d = make(3)
            d
        }
        *a + *b
    }
    let y = {
        let e = make(10)
        e
    }
    x + *y
}

fn main() {
    println("{} {}", conditional(true), conditional(false))
    println("{} {}", loop_reinit(), sometimes_moved())
    println("{} {} {}", early_exits(3), early_exits(1), early_exits(100))
    println("{}", find_big())
    println("{}", reassign())
    println("{}", temporaries())
    println(
        "{} {} {}",
        arms(Circle(make(1))),
        arms(Rect(make(2), make(3))),
        arms(Shape.Empty)
    )
    println("{}", arms_without_moves(Rect(make(1), make(2))))
    println(
        "{} {}",
        alternatives(Rect(make(1), make(2))),
        alternatives(Circle(make(3)))
    )
    println(
        "{}",
        rest_pattern(Pair { a: make(1), b: make(2) }, (make(3), make(4), 5))
    )
    println("{} {}", temporary_scrutinee(4), temporary_scrutinee(5))
    println(
        "{} {} {} {}",
        guarded(Circle(make(20))),
        guarded(Circle(make(5))),
        guarded(Rect(make(2), make(2))),
        guarded(Rect(make(2), make(3)))
    )
    println("{} {}", drain(list(4)), countdown())
    println(
        "{} {} {}",
        if_lets(Rect(make(2), make(3))),
        if_lets(Circle(make(4))),
        if_lets(Shape.Empty)
    )
    println("{}", nested())
    var l = list(3)
    l = list(2)
    println("{:?}", l)
}

// expect:
// 1 12
// 15 107
// 1002 1000 5
// 16
// 23
// 25
// 1 2 0
// 1
// 2 3
// 10
// 4 0
// 20 1005 4 -1
// 10 126
// 6 4 0
// 14
// Cons(1, Cons(2, Nil))
```

Create `tests/run/drops_panic.fe`:

```ferro
// A panic ends the program at once: the boxes alive at that point are not
// dropped, and the program exits with status 101.
type Node struct {
    val: int
    next: Box[int]
}

fn check(n: Box[int]) -> int {
    let local = Box.new(Node { val: *n, next: Box.new(2) })
    if local.val > 2 {
        panic("too big")
    }
    *n + *local.next
}

fn main() {
    let held = Box.new(1)
    println("{}", check(Box.new(1)))
    println("{}", check(Box.new(*held + 2)))
    println("unreachable")
}

// expect:
// 3
// expect-exit: 101
// expect-stderr: panic at drops_panic.fe:11:9: too big
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `boxes.fe`, `drops.fe` and `drops_panic.fe` fail to compile (E0101 at the `[` of `Box[...]`, E0201 for `Box`); `box_errors.fe` and `box_moves.fe` report `expected [...] got [...]` mismatches (parse and name errors instead of E0236/E0306/E0310/E0301). All other tests pass.

- [ ] **Step 3: Implement**

Apply the changes below; `crates/ferro_borrowck/src/drops.rs` is new.

Create `crates/ferro_borrowck/src/drops.rs`:

```rust
//! Drop elaboration: decides which of the drops that lowering emitted
//! actually run.
//!
//! Lowering drops every local that needs it at every exit from its scope,
//! whether or not it still holds a value there. Using the initialization
//! dataflow, each drop of a whole local `L` is
//!
//! - removed if `L` holds no value on any path that reaches it (it was
//!   moved, or never assigned);
//! - kept as it is if `L` holds a value on every path;
//! - otherwise guarded by a *drop flag*: a new `bool` local that is true
//!   exactly while `L` holds a value.
//!
//! A flag is set to true after each assignment of all of `L`, and to false
//! at entry (unless `L` is a parameter) and after each move, consume or
//! drop of `L`. A call that assigns `L` sets the flag at the start of the
//! block it returns to, which has the call as its only predecessor. A
//! call that moves `L` into an argument clears the flag before the call.
//!
//! Drops of parts of a local (`p.b` before `p.b = v`, the residue of a
//! pattern) are kept as they are: E0301 guarantees the local holds a
//! value there.

use std::collections::HashMap;

use ferro_fir::*;

use crate::init::{Effect, InitAnalysis, InitState, statement_effects, terminator_effects};

/// Elaborates the drops of every function. Runs after `check`, on a
/// program without errors.
pub fn elaborate_drops(m: &mut FirModule) {
    for f in &mut m.fns {
        elaborate_fn(f);
    }
}

/// What happens to one `Drop` of a whole local.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Remove,
    Keep,
    Flag,
}

fn elaborate_fn(f: &mut FirFn) {
    let decisions = decide(f);
    let mut flags: HashMap<Local, Local> = HashMap::new();
    let mut order: Vec<_> = decisions.iter().collect();
    order.sort_by_key(|(k, _)| **k);
    for (&(bb, i), &d) in order {
        if d == Decision::Flag
            && let StatementKind::Drop { place, .. } = &f.blocks[bb].stmts[i].kind
            && !flags.contains_key(&place.local)
        {
            f.locals.push(LocalDecl {
                ty: Ty::BOOL,
                name: None,
            });
            flags.insert(place.local, Local(f.locals.len() as u32 - 1));
        }
    }
    // Where a call returns, the flag of its destination is set.
    let mut call_inits: HashMap<usize, Local> = HashMap::new();
    for bb in &f.blocks {
        if let Terminator::Call {
            dest,
            target: Some(t),
            ..
        } = &bb.term
            && dest.proj.is_empty()
            && flags.contains_key(&dest.local)
        {
            call_inits.insert(t.0 as usize, dest.local);
        }
    }
    let param_count = f.param_count;
    for (bb, block) in f.blocks.iter_mut().enumerate() {
        let old = std::mem::take(&mut block.stmts);
        let mut stmts = vec![];
        if bb == 0 {
            let mut entry: Vec<(Local, Local)> = flags.iter().map(|(&l, &f)| (l, f)).collect();
            entry.sort_by_key(|(l, _)| l.0);
            let span = old.first().map(|s| s.span).unwrap_or_default();
            for (l, flag) in entry {
                let is_param = (1..=param_count).contains(&(l.0 as usize));
                stmts.push(set_flag(flag, is_param, span));
            }
        }
        if let Some(l) = call_inits.get(&bb) {
            let span = old.first().map(|s| s.span).unwrap_or_default();
            stmts.push(set_flag(flags[l], true, span));
        }
        for (i, mut s) in old.into_iter().enumerate() {
            if let Some(d) = decisions.get(&(bb, i)) {
                let StatementKind::Drop { place, flag } = &mut s.kind else {
                    unreachable!("decisions are about drops");
                };
                match d {
                    Decision::Remove => continue,
                    Decision::Keep => {}
                    Decision::Flag => *flag = Some(flags[&place.local]),
                }
            }
            let updates = flag_updates(&statement_effects(&s), &flags);
            let span = s.span;
            stmts.push(s);
            for (flag, value) in updates {
                stmts.push(set_flag(flag, value, span));
            }
        }
        // Moves into call arguments clear their flags before the call.
        let span = crate::init::terminator_span(&block.term);
        for (flag, value) in flag_updates(&terminator_effects(&block.term), &flags) {
            if !value {
                stmts.push(set_flag(flag, false, span));
            }
        }
        block.stmts = stmts;
    }
}

/// The decision for every `Drop` of a whole local, by (block, statement
/// index). Drops in blocks that can't be reached are removed.
fn decide(f: &FirFn) -> HashMap<(usize, usize), Decision> {
    let analysis = InitAnalysis::compute(f);
    let mut decisions = HashMap::new();
    for (bb, block) in f.blocks.iter().enumerate() {
        let mut state: Option<InitState> = analysis.entry(BlockId(bb as u32)).cloned();
        for (i, s) in block.stmts.iter().enumerate() {
            if let StatementKind::Drop { place, .. } = &s.kind
                && place.proj.is_empty()
            {
                let d = match &state {
                    None => Decision::Remove,
                    Some(state) => {
                        let init = state.local(place.local);
                        if !init.maybe_init {
                            Decision::Remove
                        } else if init.maybe_uninit {
                            Decision::Flag
                        } else {
                            Decision::Keep
                        }
                    }
                };
                decisions.insert((bb, i), d);
            }
            if let Some(state) = &mut state {
                for e in statement_effects(s) {
                    state.apply(e, s.span);
                }
            }
        }
    }
    decisions
}

/// The values the flags of `flags` must have after `effects`: the last
/// effect on each flagged local decides.
fn flag_updates(effects: &[Effect], flags: &HashMap<Local, Local>) -> Vec<(Local, bool)> {
    let mut out: Vec<(Local, bool)> = vec![];
    for e in effects {
        let (l, value) = match *e {
            Effect::Init(l) => (l, true),
            Effect::Move(l) | Effect::Drop(l) => (l, false),
            Effect::Use(_) => continue,
        };
        let Some(&flag) = flags.get(&l) else {
            continue;
        };
        out.retain(|(f, _)| *f != flag);
        out.push((flag, value));
    }
    out
}

fn set_flag(flag: Local, value: bool, span: ferro_diag::Span) -> Statement {
    Statement {
        kind: StatementKind::Assign(Place::local(flag), Rvalue::Use(Operand::bool(value))),
        span,
    }
}

#[cfg(test)]
mod tests {
    use ferro_diag::{Diagnostics, SourceFile};
    use ferro_syntax::{Interner, parse};

    use super::*;

    /// The elaborated FIR of function `index` of `src`.
    fn elaborated(src: &str, index: usize) -> String {
        let file = SourceFile::new("t.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let m = parse(&file, &mut interner, &mut diags);
        let t = ferro_sema::check(&m, &interner, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        let mut fir = ferro_fir::lower_module(&m, &t, &interner);
        crate::check(&fir, &mut diags);
        assert!(!diags.has_errors(), "{:?}", diags.into_vec());
        elaborate_drops(&mut fir);
        ferro_fir::validate(&fir).unwrap();
        pretty_fn(&fir, &fir.fns[index])
    }

    #[test]
    fn drops_at_scope_end_are_unconditional() {
        // Locals are dropped in reverse order; the temporary moved into
        // the tuple needs no drop.
        let src = "fn f() {\n    let a = Box.new(1)\n    let b = (Box.new(2), 3)\n}\nfn main() {}";
        let expected = "\
fn f() -> () {
    let _1: Box[i64] // a
    let _2: (Box[i64], i64) // b
    let _3: Box[i64]
  bb0:
    _1 = box_new(1)
    _3 = box_new(2)
    _2 = (Box[i64], i64) { move _3, 3 }
    _0 = ()
    drop _2
    drop _1
    return
}
";
        assert_eq!(elaborated(src, 0), expected);
    }

    #[test]
    fn moved_values_are_not_dropped() {
        // `b` is moved into `take` and the parameter `a` into the return
        // value: neither is dropped.
        let src = "fn take(b: Box[int]) {}
fn f(a: Box[int]) -> Box[int] {
    let b = Box.new(1)
    take(b)
    a
}
fn main() {}";
        let expected = "\
fn f(_1: Box[i64]) -> Box[i64] {
    let _2: Box[i64] // b
    let _3: ()
  bb0:
    _2 = box_new(1)
    _3 = take(move _2) -> bb1
  bb1:
    _0 = move _1
    return
}
";
        assert_eq!(elaborated(src, 1), expected);
    }

    #[test]
    fn conditional_moves_need_flags() {
        // `a` is moved on one path only: its drop at the end of the block
        // runs if the flag `_3` says it still holds a value. The flag is
        // cleared before the call that moves `a`.
        let src = "fn take(b: Box[int]) {}
fn f(c: bool) {
    let a = Box.new(1)
    if c { take(a) }
}
fn main() {}";
        let expected = "\
fn f(_1: bool) -> () {
    let _2: Box[i64] // a
    let _3: bool
  bb0:
    _3 = false
    _2 = box_new(1)
    _3 = true
    branch _1 -> bb1, bb2
  bb1:
    _3 = false
    _0 = take(move _2) -> bb4
  bb2:
    _0 = ()
    goto bb3
  bb3:
    drop _2 if _3
    _3 = false
    return
  bb4:
    goto bb3
}
";
        assert_eq!(elaborated(src, 1), expected);
    }

    #[test]
    fn reassignment_drops_the_old_value() {
        // In the loop, `a` may have been moved by `take`: the assignment
        // drops the old value only if the flag is set, then sets it. A call
        // that assigns `a` sets the flag where it returns.
        let src = "fn take(b: Box[int]) {}
fn make() -> Box[int] { Box.new(0) }
fn f(c: bool) {
    var a = make()
    while c {
        if c { take(a) }
        a = Box.new(2)
    }
}
fn main() {}";
        let got = elaborated(src, 2);
        assert!(
            got.contains("_2 = make() -> bb1\n  bb1:\n    _6 = true\n"),
            "{got}"
        );
        assert!(
            got.contains("drop _2 if _6\n    _6 = false\n    _2 = move _5\n    _6 = true\n"),
            "{got}"
        );
        // After the loop, `a` always holds a value.
        assert!(got.contains("    drop _2\n"), "{got}");
    }
}
```

Modify `crates/ferro_borrowck/src/init.rs`:

```diff
diff --git a/crates/ferro_borrowck/src/init.rs b/crates/ferro_borrowck/src/init.rs
index 379e9c0..726118f 100644
--- a/crates/ferro_borrowck/src/init.rs
+++ b/crates/ferro_borrowck/src/init.rs
@@ -20,6 +20,10 @@ pub enum Effect {
     Move(Local),
     /// The whole local is assigned.
     Init(Local),
+    /// The whole local is dropped: it holds no value afterwards. Dropping
+    /// a value that was moved away is not a use (elaboration removes such
+    /// drops).
+    Drop(Local),
 }
 
 /// The effects of `s`, in order.
@@ -31,6 +35,11 @@ pub fn statement_effects(s: &Statement) -> Vec<Effect> {
             out.push(write_effect(place));
         }
         StatementKind::Consume(place) => out.push(Effect::Move(place.local)),
+        StatementKind::Drop { place, .. } => out.push(if place.proj.is_empty() {
+            Effect::Drop(place.local)
+        } else {
+            Effect::Use(place.local)
+        }),
     }
     out
 }
@@ -72,7 +81,11 @@ fn operand_effect(op: &Operand, out: &mut Vec<Effect>) {
 
 fn rvalue_effects(rv: &Rvalue, out: &mut Vec<Effect>) {
     match rv {
-        Rvalue::Use(a) | Rvalue::Unary(_, a) | Rvalue::Cast(a, _) => operand_effect(a, out),
+        Rvalue::Use(a)
+        | Rvalue::Unary(_, a)
+        | Rvalue::Cast(a, _)
+        | Rvalue::BoxNew(a)
+        | Rvalue::BoxInner(a) => operand_effect(a, out),
         Rvalue::Binary(_, a, b) => {
             operand_effect(a, out);
             operand_effect(b, out);
@@ -157,6 +170,11 @@ impl InitState {
                     moved_at: None,
                 }
             }
+            Effect::Drop(l) => {
+                let local = &mut self.locals[l.0 as usize];
+                local.maybe_init = false;
+                local.maybe_uninit = true;
+            }
         }
     }
 
```

Modify `crates/ferro_borrowck/src/lib.rs`:

```diff
diff --git a/crates/ferro_borrowck/src/lib.rs b/crates/ferro_borrowck/src/lib.rs
index 9e2e7fe..fbd4457 100644
--- a/crates/ferro_borrowck/src/lib.rs
+++ b/crates/ferro_borrowck/src/lib.rs
@@ -4,11 +4,15 @@
 //! - `init`: which locals may be initialized, uninitialized or moved at
 //!   each point of a function (a forward dataflow analysis).
 //! - `check`: use of a moved value (E0301).
+//! - `drops`: drop elaboration, which removes the drops of values that
+//!   were moved away and guards uncertain ones with drop flags.
 //!
 //! The rules that need no dataflow (where references may go, what may be
 //! moved at all) are checked earlier, by `ferro_sema`.
 
 mod check;
+mod drops;
 pub mod init;
 
 pub use check::check;
+pub use drops::elaborate_drops;
```

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index c579703..8cc75b3 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -7,7 +7,10 @@ use ferro_fir::*;
 
 mod types;
 
-use types::{c_type, clone_value, field_name, int_c_type, variant_field_name, write_value};
+use types::{
+    box_inner_fn, box_new_fn, c_type, clone_value, drop_fn, field_name, int_c_type,
+    variant_field_name, write_value,
+};
 
 pub struct CodegenOptions {
     /// Panic on integer overflow (debug builds). When false, arithmetic wraps.
@@ -206,6 +209,22 @@ impl FnGen<'_> {
                 let ty = self.f.place_ty(&self.m.tcx, place);
                 clone_value(self.m, &self.place(place), ty)
             }
+            Rvalue::BoxNew(op) => {
+                let inner = self.ty(op);
+                let box_ty = self
+                    .m
+                    .tcx
+                    .lookup(&TyKind::Box(inner))
+                    .expect("box type checked by validate");
+                format!("{}({})", box_new_fn(self.m, box_ty), self.operand(op))
+            }
+            Rvalue::BoxInner(op) => {
+                format!(
+                    "{}({})",
+                    box_inner_fn(self.m, self.ty(op)),
+                    self.operand(op)
+                )
+            }
             Rvalue::Variant(ty, v, ops) => {
                 let c_ty = c_type(self.m, *ty);
                 if ops.is_empty() {
@@ -273,6 +292,14 @@ impl FnGen<'_> {
             }
             // Only the borrow checker cares about consumed values.
             StatementKind::Consume(_) => {}
+            StatementKind::Drop { place, flag } => {
+                let ty = self.f.place_ty(&self.m.tcx, place);
+                let call = format!("{}(&{});", drop_fn(self.m, ty), self.place(place));
+                let _ = match flag {
+                    None => writeln!(self.out, "    {call}"),
+                    Some(f) => writeln!(self.out, "    if (_{}) {call}", f.0),
+                };
+            }
         }
     }
 
```

Modify `crates/ferro_codegen_c/src/types.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/types.rs b/crates/ferro_codegen_c/src/types.rs
index 29b5d67..9312367 100644
--- a/crates/ferro_codegen_c/src/types.rs
+++ b/crates/ferro_codegen_c/src/types.rs
@@ -1,6 +1,10 @@
 //! C representations of Ferro types: type names, type definitions for
-//! compound types, and the generated `{:?}` printers and `.clone()`
-//! functions.
+//! compound types, and the generated functions for them: `{:?}`
+//! printers, `.clone()`, drop glue, and allocating and unboxing boxes.
+//!
+//! A `Box[T]` is a `T *` to memory from `ferro_alloc`. Every compound
+//! type gets a forward `typedef` first, so a type can hold a box of
+//! itself.
 
 use std::collections::HashSet;
 use std::fmt::Write;
@@ -18,7 +22,16 @@ pub(crate) fn c_type(m: &FirModule, ty: Ty) -> String {
         TyKind::Unit | TyKind::Never | TyKind::Error => "ferro_unit".to_string(),
         TyKind::Tuple(_) => format!("ferro_tup{}", ty.0),
         TyKind::Adt(id) => format!("ferro_adt{}_{}", id.0, m.tcx.adt(*id).name),
-        TyKind::Ref(_, inner) => format!("{} *", c_type(m, *inner)),
+        TyKind::Ref(_, inner) | TyKind::Box(inner) => format!("{} *", c_type(m, *inner)),
+    }
+}
+
+/// A C identifier for a type with generated functions: its C type name
+/// for a compound type, `ferro_box<id>` for a box.
+fn type_ident(m: &FirModule, ty: Ty) -> String {
+    match m.tcx.kind(ty) {
+        TyKind::Box(_) => format!("ferro_box{}", ty.0),
+        _ => c_type(m, ty),
     }
 }
 
@@ -74,7 +87,14 @@ fn is_compound(m: &FirModule, ty: Ty) -> bool {
     matches!(m.tcx.kind(ty), TyKind::Tuple(_) | TyKind::Adt(_))
 }
 
-/// Every compound type in the program, each after the types it contains.
+/// Types whose clones are made by a generated function: compound types
+/// and boxes.
+fn has_clone_fn(m: &FirModule, ty: Ty) -> bool {
+    is_compound(m, ty) || matches!(m.tcx.kind(ty), TyKind::Box(_))
+}
+
+/// Every compound type in the program, each after the types it contains
+/// (a box only points to its contents, so they can come later).
 fn compound_types_in_order(m: &FirModule) -> Vec<Ty> {
     fn visit(m: &FirModule, ty: Ty, seen: &mut HashSet<Ty>, order: &mut Vec<Ty>) {
         if !is_compound(m, ty) || !seen.insert(ty) {
@@ -98,30 +118,63 @@ fn debug_fn(m: &FirModule, ty: Ty) -> String {
     format!("ferro_dbg_{}", c_type(m, ty))
 }
 
-/// The name of the generated `.clone()` function for a compound type.
+/// The name of the generated `.clone()` function for a compound type or
+/// a box.
 fn clone_fn(m: &FirModule, ty: Ty) -> String {
-    format!("ferro_clone_{}", c_type(m, ty))
+    format!("ferro_clone_{}", type_ident(m, ty))
+}
+
+/// The name of the generated function that drops a value of a type that
+/// needs dropping, given a pointer to it.
+pub(crate) fn drop_fn(m: &FirModule, ty: Ty) -> String {
+    format!("ferro_drop_{}", type_ident(m, ty))
+}
+
+/// The name of the generated function that allocates a box of type `ty`
+/// holding a given value.
+pub(crate) fn box_new_fn(m: &FirModule, ty: Ty) -> String {
+    format!("ferro_new_{}", type_ident(m, ty))
+}
+
+/// The name of the generated function that takes the value out of a box
+/// of type `ty` and frees it.
+pub(crate) fn box_inner_fn(m: &FirModule, ty: Ty) -> String {
+    format!("ferro_unbox_{}", type_ident(m, ty))
 }
 
 /// A C expression for a clone of the lvalue `v` of type `ty`.
 pub(crate) fn clone_value(m: &FirModule, v: &str, ty: Ty) -> String {
-    if is_compound(m, ty) {
+    if has_clone_fn(m, ty) {
         format!("{}(&{v})", clone_fn(m, ty))
     } else {
         v.to_string()
     }
 }
 
-/// Emits the C definitions of all compound types, their `{:?}` printers
-/// and their `.clone()` functions.
+/// The parameter declaration `p` of a function that reads a value of type
+/// `ty` through a pointer, without changing it.
+fn const_ptr_param(m: &FirModule, ty: Ty) -> String {
+    match m.tcx.kind(ty) {
+        // `const T **` would make the pointee const, not the pointer.
+        TyKind::Box(_) => format!("{} const *p", c_type(m, ty)),
+        _ => format!("const {} *p", c_type(m, ty)),
+    }
+}
+
+/// Emits the C definitions of all compound types and the generated
+/// functions of all types.
 pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
     let order = compound_types_in_order(m);
     for &ty in &order {
         let name = c_type(m, ty);
-        let _ = writeln!(out, "typedef struct {name} {{");
+        let _ = writeln!(out, "typedef struct {name} {name};");
+    }
+    for &ty in &order {
+        let name = c_type(m, ty);
+        let _ = writeln!(out, "struct {name} {{");
         if let Some(def) = enum_def(m, ty) {
             emit_enum_body(m, def, out);
-            let _ = writeln!(out, "}} {name};");
+            let _ = writeln!(out, "}};");
             continue;
         }
         let fields = components(m, ty);
@@ -132,8 +185,23 @@ pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
         for (i, c) in fields.into_iter().enumerate() {
             let _ = writeln!(out, "    {} {};", c_type(m, c), field_name(m, ty, i as u32));
         }
-        let _ = writeln!(out, "}} {name};");
+        let _ = writeln!(out, "}};");
+    }
+    let boxes: Vec<Ty> = m
+        .tcx
+        .all()
+        .filter(|&ty| matches!(m.tcx.kind(ty), TyKind::Box(_)))
+        .collect();
+    for &ty in &boxes {
+        emit_box_fns(m, ty, out);
     }
+    let cloned: Vec<Ty> = order.iter().chain(&boxes).copied().collect();
+    let dropped: Vec<Ty> = cloned
+        .iter()
+        .copied()
+        .filter(|&ty| m.tcx.needs_drop(ty))
+        .collect();
+    // Prototypes first: the functions of recursive types call each other.
     for &ty in &order {
         let _ = writeln!(
             out,
@@ -142,23 +210,166 @@ pub(crate) fn emit_types(m: &FirModule, out: &mut String) {
             c_type(m, ty)
         );
     }
-    for &ty in &order {
-        emit_debug_fn(m, ty, out);
-    }
-    for &ty in &order {
-        // No compound type owns memory yet, so a clone is a bitwise copy.
-        let name = c_type(m, ty);
+    for &ty in &cloned {
         let _ = writeln!(
             out,
-            "static {name} {}(const {name} *p) {{\n    return *p;\n}}",
-            clone_fn(m, ty)
+            "static {} {}({});",
+            c_type(m, ty),
+            clone_fn(m, ty),
+            const_ptr_param(m, ty)
         );
     }
-    if !order.is_empty() {
+    for &ty in &dropped {
+        let _ = writeln!(out, "static void {}({} *p);", drop_fn(m, ty), c_type(m, ty));
+    }
+    for &ty in &order {
+        emit_debug_fn(m, ty, out);
+    }
+    for &ty in &cloned {
+        emit_clone_fn(m, ty, out);
+    }
+    for &ty in &dropped {
+        emit_drop_fn(m, ty, out);
+    }
+    if !order.is_empty() || !boxes.is_empty() {
         out.push('\n');
     }
 }
 
+/// `ferro_new_<box>` and `ferro_unbox_<box>` for the box type `ty`.
+fn emit_box_fns(m: &FirModule, ty: Ty, out: &mut String) {
+    let TyKind::Box(inner) = *m.tcx.kind(ty) else {
+        unreachable!("not a box");
+    };
+    let t = c_type(m, inner);
+    let _ = writeln!(
+        out,
+        "static {t} *{}({t} v) {{\n    {t} *p = ferro_alloc(sizeof({t}));\n    *p = v;\n    return p;\n}}",
+        box_new_fn(m, ty)
+    );
+    let _ = writeln!(
+        out,
+        "static {t} {}({t} *p) {{\n    {t} v = *p;\n    ferro_free(p);\n    return v;\n}}",
+        box_inner_fn(m, ty)
+    );
+}
+
+/// The fields of a value of type `ty` (a struct, tuple or enum) that need
+/// dropping, so also more than a bitwise clone. Each is the enum variant
+/// it belongs to (`None` for a struct or tuple), its C lvalue through the
+/// pointer `p`, and its type.
+fn owned_parts(m: &FirModule, ty: Ty) -> Vec<(Option<u32>, String, Ty)> {
+    let tcx = &m.tcx;
+    let mut parts = vec![];
+    match tcx.kind(ty) {
+        TyKind::Adt(id) if tcx.adt(*id).is_enum() => {
+            for (vi, v) in tcx.adt(*id).variants().iter().enumerate() {
+                for fd in &v.fields {
+                    let lvalue = format!("p->u.v{vi}.f_{}", fd.name);
+                    parts.push((Some(vi as u32), lvalue, fd.ty));
+                }
+            }
+        }
+        _ => {
+            for (i, c) in components(m, ty).into_iter().enumerate() {
+                parts.push((None, format!("p->{}", field_name(m, ty, i as u32)), c));
+            }
+        }
+    }
+    parts.retain(|(_, _, t)| tcx.needs_drop(*t));
+    parts
+}
+
+/// Adds `line(lvalue, type)` to `body` for each owned field of `ty`,
+/// inside a `switch` on the tag for an enum.
+fn per_part(
+    m: &FirModule,
+    ty: Ty,
+    body: &mut Vec<String>,
+    mut line: impl FnMut(&str, Ty) -> String,
+) {
+    let parts = owned_parts(m, ty);
+    if enum_def(m, ty).is_none() {
+        for (_, lvalue, t) in &parts {
+            body.push(line(lvalue, *t));
+        }
+        return;
+    }
+    if parts.is_empty() {
+        return;
+    }
+    body.push("switch (p->tag) {".to_string());
+    let mut current = None;
+    for (vi, lvalue, t) in &parts {
+        if *vi != current {
+            if current.is_some() {
+                body.push("    break;".to_string());
+            }
+            body.push(format!("case {}:", vi.unwrap()));
+            current = *vi;
+        }
+        body.push(format!("    {}", line(lvalue, *t)));
+    }
+    body.push("    break;".to_string());
+    body.push("}".to_string());
+}
+
+/// `ferro_clone_<ty>`: a deep copy. Boxes are copied with their contents;
+/// everything else is copied bitwise.
+fn emit_clone_fn(m: &FirModule, ty: Ty, out: &mut String) {
+    let name = c_type(m, ty);
+    let _ = writeln!(
+        out,
+        "static {name} {}({}) {{",
+        clone_fn(m, ty),
+        const_ptr_param(m, ty)
+    );
+    let mut body = vec![];
+    if let TyKind::Box(inner) = *m.tcx.kind(ty) {
+        let t = c_type(m, inner);
+        body.push(format!("{t} *r = ferro_alloc(sizeof({t}));"));
+        body.push(format!("*r = {};", clone_value(m, "(**p)", inner)));
+    } else {
+        body.push(format!("{name} r = *p;"));
+        per_part(m, ty, &mut body, |lvalue, t| {
+            let r = lvalue.replacen("p->", "r.", 1);
+            format!("{r} = {};", clone_value(m, lvalue, t))
+        });
+    }
+    body.push("return r;".to_string());
+    for line in body {
+        let _ = writeln!(out, "    {line}");
+    }
+    out.push_str("}\n");
+}
+
+/// `ferro_drop_<ty>`: frees every box in the value at `p`. The fields of
+/// a struct or tuple are dropped in declaration order; a box drops its
+/// contents, then frees its memory.
+fn emit_drop_fn(m: &FirModule, ty: Ty, out: &mut String) {
+    let _ = writeln!(
+        out,
+        "static void {}({} *p) {{",
+        drop_fn(m, ty),
+        c_type(m, ty)
+    );
+    let mut body = vec![];
+    if let TyKind::Box(inner) = *m.tcx.kind(ty) {
+        if m.tcx.needs_drop(inner) {
+            body.push(format!("{}(*p);", drop_fn(m, inner)));
+        }
+        body.push("ferro_free(*p);".to_string());
+    } else {
+        per_part(m, ty, &mut body, |lvalue, t| {
+            format!("{}(&{lvalue});", drop_fn(m, t))
+        });
+    }
+    for line in body {
+        let _ = writeln!(out, "    {line}");
+    }
+    out.push_str("}\n");
+}
+
 /// The members of an enum's C struct: a tag, then a union with one struct
 /// per variant that has fields (C doesn't allow empty structs).
 fn emit_enum_body(m: &FirModule, def: &AdtDef, out: &mut String) {
@@ -265,7 +476,9 @@ pub(crate) fn write_value(m: &FirModule, stream: &str, v: &str, ty: Ty, debug: b
         TyKind::Bool => format!("ferro_write_bool({stream}, {v});"),
         TyKind::Unit | TyKind::Never | TyKind::Error => write_lit(stream, "()"),
         TyKind::Tuple(_) | TyKind::Adt(_) => format!("{}({stream}, {v});", debug_fn(m, ty)),
-        // References print what they point to, as in Rust.
-        TyKind::Ref(_, inner) => write_value(m, stream, &format!("(*{v})"), *inner, debug),
+        // References and boxes print what they point to, as in Rust.
+        TyKind::Ref(_, inner) | TyKind::Box(inner) => {
+            write_value(m, stream, &format!("(*{v})"), *inner, debug)
+        }
     }
 }
```

Modify `crates/ferro_driver/src/lib.rs`:

```diff
diff --git a/crates/ferro_driver/src/lib.rs b/crates/ferro_driver/src/lib.rs
index 3eeda63..69153db 100644
--- a/crates/ferro_driver/src/lib.rs
+++ b/crates/ferro_driver/src/lib.rs
@@ -83,7 +83,7 @@ pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<D
     if diags.has_errors() {
         return Err(diags.into_vec());
     }
-    let fir = stage("lower", timings, || {
+    let mut fir = stage("lower", timings, || {
         ferro_fir::lower_module(&module, &tables, &interner)
     });
     stage("borrowck", timings, || {
@@ -92,6 +92,9 @@ pub fn check(file: &SourceFile, timings: &mut Timings) -> Result<Frontend, Vec<D
     if diags.has_errors() {
         return Err(diags.into_vec());
     }
+    stage("drops", timings, || {
+        ferro_borrowck::elaborate_drops(&mut fir)
+    });
     Ok(Frontend {
         module,
         interner,
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index d250c0d..01085f4 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -15,7 +15,7 @@ pub struct BlockId(pub u32);
 pub enum Proj {
     /// The n-th field of a tuple or struct (in declaration order).
     Field(u32),
-    /// The value a reference points to.
+    /// The value a reference points to, or the contents of a box.
     Deref,
     /// Field `field` of variant `variant` of an enum. Only valid when the
     /// enum holds that variant.
@@ -102,8 +102,13 @@ pub enum Rvalue {
     /// The index of the variant an enum place holds, as a `u32`.
     Discriminant(Place),
     /// A copy of the value at the place, made by `.clone()`. The place is
-    /// only read.
+    /// only read. Boxes are copied with their contents.
     Clone(Place),
+    /// `Box.new(x)`: allocates a box and moves the operand into it.
+    BoxNew(Operand),
+    /// `Box.into_inner(b)`: the contents of the box operand. The box's
+    /// memory is freed; the contents are moved out, not dropped.
+    BoxInner(Operand),
 }
 
 #[derive(Clone, Debug)]
@@ -120,6 +125,16 @@ pub enum StatementKind {
     /// took it apart (a moving `match` arm, `if let`, `while let` or
     /// `let`). It counts as a move; it generates no code.
     Consume(Place),
+    /// Drops the value at `place`: frees every box it owns. Lowering emits
+    /// one for every local that needs dropping at every exit from its
+    /// scope; drop elaboration (in `ferro_borrowck`) then removes those
+    /// of locals that can't hold a value there, and gives a `flag` to
+    /// those that may or may not: the drop runs only if the `bool` local
+    /// `flag` is true.
+    Drop {
+        place: Place,
+        flag: Option<Local>,
+    },
 }
 
 #[derive(Clone, Debug)]
@@ -223,7 +238,7 @@ pub fn project_ty(tcx: &TyCtx, ty: Ty, p: Proj) -> Option<Ty> {
     match (tcx.kind(ty), p) {
         (TyKind::Tuple(elems), Proj::Field(i)) => elems.get(i as usize).copied(),
         (TyKind::Adt(id), Proj::Field(i)) => tcx.adt(*id).fields().get(i as usize).map(|f| f.ty),
-        (TyKind::Ref(_, inner), Proj::Deref) => Some(*inner),
+        (TyKind::Ref(_, inner) | TyKind::Box(inner), Proj::Deref) => Some(*inner),
         (TyKind::Adt(id), Proj::VariantField { variant, field }) => {
             let v = tcx.adt(*id).variants().get(variant as usize)?;
             v.fields.get(field as usize).map(|f| f.ty)
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index ad847f9..4969ef3 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -11,6 +11,16 @@
 //! isn't Copy (`Operand::Move`); sema has checked that such a place is a
 //! whole variable. `print` arguments, `&` operands, field bases, `&self`
 //! receivers and scrutinees are read without moving.
+//!
+//! Lowering keeps a stack of *drop scopes*: a function's parameters, the
+//! variables of each block, match arm and `if let`/`while let`, and the
+//! temporaries of each statement, block tail, condition and guard. Every
+//! local whose type needs dropping is recorded in its scope, and every
+//! exit from a scope (its end, `break`, `continue`, `return`) drops all
+//! of them, innermost first. Most of those drops are of values that were
+//! moved away or never assigned on the way there; drop elaboration in
+//! `ferro_borrowck` removes those, and guards the uncertain ones with
+//! flags.
 
 use std::collections::HashMap;
 
@@ -44,6 +54,31 @@ struct LoopFrame {
     continue_bb: BlockId,
     /// Where `break value` writes; `None` for `while` loops.
     dest: Option<Place>,
+    /// The number of drop scopes outside the loop: `break` and `continue`
+    /// drop the locals of the scopes above it.
+    scope_depth: usize,
+}
+
+#[derive(Clone, Copy, PartialEq, Eq)]
+enum ScopeKind {
+    /// Holds variables: a function's parameters, a block's `let`s, or the
+    /// bindings of a match arm, `if let` or `while let` (and the
+    /// temporaries made directly in it).
+    Vars,
+    /// Holds only the temporaries of a statement, a block tail, a
+    /// condition or a guard.
+    Temps,
+}
+
+/// The locals that need dropping when control leaves a scope.
+struct DropScope {
+    kind: ScopeKind,
+    /// In declaration order; dropped in reverse.
+    locals: Vec<Local>,
+    /// Set while a match guard runs: the arm's bindings are bitwise copies
+    /// that still belong to the scrutinee, so leaving the arm from inside
+    /// the guard must not drop them.
+    suspended: bool,
 }
 
 struct FnLowerer<'a> {
@@ -56,6 +91,7 @@ struct FnLowerer<'a> {
     cur: BlockId,
     local_map: HashMap<LocalId, Local>,
     loops: Vec<LoopFrame>,
+    scopes: Vec<DropScope>,
 }
 
 fn return_place() -> Place {
@@ -74,6 +110,7 @@ impl<'a> FnLowerer<'a> {
             cur: BlockId(0),
             local_map: HashMap::new(),
             loops: vec![],
+            scopes: vec![],
         }
     }
 
@@ -83,13 +120,16 @@ impl<'a> FnLowerer<'a> {
             ty: info.sig.ret,
             name: None,
         });
+        self.push_scope(ScopeKind::Vars);
         for &p in &info.params {
             let l = self.t.local(p);
             let local = self.new_local(l.ty, Some(self.interner.get(l.name).to_string()));
             self.local_map.insert(p, local);
+            self.register(local, ScopeKind::Vars);
         }
         self.cur = self.new_block();
         self.lower_block_into(&return_place(), &decl.body);
+        self.pop_scope(decl.body.span);
         self.terminate(Terminator::Return);
         let base = self.interner.get(info.name).to_string();
         let (name, symbol) = match info.owner.and_then(|t| self.t.tcx.adt_of(t)) {
@@ -113,8 +153,11 @@ impl<'a> FnLowerer<'a> {
         Local(self.locals.len() as u32 - 1)
     }
 
+    /// A new temporary, dropped at the end of the innermost scope.
     fn temp(&mut self, ty: Ty) -> Place {
-        Place::local(self.new_local(ty, None))
+        let local = self.new_local(ty, None);
+        self.register(local, ScopeKind::Temps);
+        Place::local(local)
     }
 
     fn new_block(&mut self) -> BlockId {
@@ -158,6 +201,81 @@ impl<'a> FnLowerer<'a> {
         self.terminate(Terminator::Goto(target));
     }
 
+    // ----- drop scopes ---------------------------------------------------
+
+    fn push_scope(&mut self, kind: ScopeKind) {
+        self.scopes.push(DropScope {
+            kind,
+            locals: vec![],
+            suspended: false,
+        });
+    }
+
+    /// Records `local` for dropping: a variable in the innermost `Vars`
+    /// scope, a temporary in the innermost scope.
+    fn register(&mut self, local: Local, kind: ScopeKind) {
+        if !self.t.tcx.needs_drop(self.locals[local.0 as usize].ty) {
+            return;
+        }
+        let scope = self
+            .scopes
+            .iter_mut()
+            .rev()
+            .find(|s| kind == ScopeKind::Temps || s.kind == kind)
+            .expect("the function scope holds variables");
+        scope.locals.push(local);
+    }
+
+    /// Ends the innermost scope, dropping its locals.
+    fn pop_scope(&mut self, span: Span) {
+        let depth = self.scopes.len() - 1;
+        self.drop_scopes_from(depth, span);
+        self.scopes.pop();
+    }
+
+    /// Drops the locals of every scope from `depth` up, innermost first,
+    /// for leaving them all.
+    fn drop_scopes_from(&mut self, depth: usize, span: Span) {
+        let locals: Vec<Local> = self.scopes[depth..]
+            .iter()
+            .rev()
+            .filter(|s| !s.suspended)
+            .flat_map(|s| s.locals.iter().rev().copied())
+            .collect();
+        for local in locals {
+            self.drop_place(Place::local(local), span);
+        }
+    }
+
+    fn drop_place(&mut self, place: Place, span: Span) {
+        self.push(StatementKind::Drop { place, flag: None }, span);
+    }
+
+    /// Lowers `e` to an operand in a scope of its own, so that its
+    /// temporaries are dropped before the operand is used: a condition or
+    /// a guard, which is Copy.
+    fn scoped_operand(&mut self, e: ExprId) -> Operand {
+        self.push_scope(ScopeKind::Temps);
+        let mut op = self.operand(e);
+        let has_drops = !self.scopes.last().unwrap().locals.is_empty();
+        if has_drops && let Operand::Copy(_) = op {
+            // The place may be inside a temporary about to be dropped.
+            let tmp = self.temp(self.t.ty(e));
+            self.assign(&tmp, Rvalue::Use(op), self.m.expr(e).span);
+            op = Operand::Copy(tmp);
+        }
+        self.pop_scope(self.m.expr(e).span);
+        op
+    }
+
+    /// Lowers `e` into `dest` in a scope of its own: a statement, a block
+    /// tail or an arm body, whose temporaries are dropped at its end.
+    fn lower_scoped(&mut self, dest: &Place, e: ExprId) {
+        self.push_scope(ScopeKind::Temps);
+        self.lower_into(dest, e);
+        self.pop_scope(self.m.expr(e).span);
+    }
+
     fn place_is_unit(&self, place: &Place) -> bool {
         place.proj.is_empty() && self.locals[place.local.0 as usize].ty == Ty::UNIT
     }
@@ -165,23 +283,34 @@ impl<'a> FnLowerer<'a> {
     // ----- blocks and patterns -------------------------------------------
 
     fn lower_block_into(&mut self, dest: &Place, b: &ast::Block) {
+        self.push_scope(ScopeKind::Vars);
         for stmt in &b.stmts {
-            match stmt {
-                ast::Stmt::Let { pat, init, .. } => self.lower_let(*pat, *init),
+            self.push_scope(ScopeKind::Temps);
+            let span = match stmt {
+                ast::Stmt::Let {
+                    pat, init, span, ..
+                } => {
+                    self.lower_let(*pat, *init);
+                    *span
+                }
                 ast::Stmt::Expr(e) => {
+                    // The value is discarded at the end of the statement.
                     let tmp = self.temp(self.t.ty(*e));
                     self.lower_into(&tmp, *e);
+                    self.m.expr(*e).span
                 }
-            }
+            };
+            self.pop_scope(span);
         }
         match b.tail {
-            Some(tail) => self.lower_into(dest, tail),
+            Some(tail) => self.lower_scoped(dest, tail),
             None => {
                 if self.place_is_unit(dest) {
                     self.assign_unit(dest, b.span);
                 }
             }
         }
+        self.pop_scope(b.span);
     }
 
     // ----- operands and places -------------------------------------------
@@ -227,9 +356,21 @@ impl<'a> FnLowerer<'a> {
         }
     }
 
-    /// The place of `e`, dereferenced through every reference: fields and
-    /// methods are reached through references automatically.
+    /// The place of `e`, dereferenced through every reference and box:
+    /// fields and methods are reached through both automatically.
     fn deref_place_of(&mut self, e: ExprId) -> Place {
+        let mut place = self.place_of(e);
+        let mut ty = self.t.ty(e);
+        while let Some(inner) = self.t.tcx.deref_target(ty) {
+            place = place.project(Proj::Deref);
+            ty = inner;
+        }
+        place
+    }
+
+    /// The place of `e`, dereferenced through every reference but not
+    /// through boxes: what `.clone()` copies.
+    fn strip_refs_place_of(&mut self, e: ExprId) -> Place {
         let mut place = self.place_of(e);
         let mut ty = self.t.ty(e);
         while let Some((inner, _)) = self.t.tcx.pointee(ty) {
@@ -405,9 +546,22 @@ impl<'a> FnLowerer<'a> {
                     self.call_fn(dest, id, ops, span);
                 }
                 MethodRes::Clone => {
-                    let place = self.deref_place_of(*recv);
+                    let place = self.strip_refs_place_of(*recv);
                     self.assign(dest, Rvalue::Clone(place), span);
                 }
+                MethodRes::BoxNew => {
+                    let op = self.operand(args[0]);
+                    self.assign(dest, Rvalue::BoxNew(op), span);
+                }
+                MethodRes::BoxInner => {
+                    if self.t.tcx.box_inner(self.t.ty(args[0])).is_none() {
+                        // `Box.into_inner(return)`: nothing to unbox.
+                        self.temp_of(args[0]);
+                        return;
+                    }
+                    let op = self.operand(args[0]);
+                    self.assign(dest, Rvalue::BoxInner(op), span);
+                }
             },
             ExprKind::Binary(ast::BinOp::And, a, b) => self.short_circuit(dest, *a, *b, true),
             ExprKind::Binary(ast::BinOp::Or, a, b) => self.short_circuit(dest, *a, *b, false),
@@ -418,7 +572,22 @@ impl<'a> FnLowerer<'a> {
             }
             ExprKind::Assign(op, lhs, rhs) => {
                 let place = self.place_of(*lhs);
-                let value = self.operand(*rhs);
+                let mut value = self.operand(*rhs);
+                let ty = self.t.ty(*lhs);
+                if op.is_none() && self.t.tcx.needs_drop(ty) {
+                    // The old value is dropped after the new one is
+                    // computed. A new value read from the variable being
+                    // assigned (`p = p`) is moved out of it first.
+                    if let Operand::Copy(p) | Operand::Move(p) = &value
+                        && p.local == place.local
+                    {
+                        let tmp = self.temp(ty);
+                        let read = self.read(p.clone(), ty);
+                        self.assign(&tmp, Rvalue::Use(read), span);
+                        value = Operand::Move(tmp);
+                    }
+                    self.drop_place(place.clone(), span);
+                }
                 let rvalue = match op {
                     None => Rvalue::Use(value),
                     Some(op) => Rvalue::Binary(*op, Operand::Copy(place.clone()), value),
@@ -428,7 +597,7 @@ impl<'a> FnLowerer<'a> {
             }
             ExprKind::Call(callee, args) => self.call(dest, e, *callee, args),
             ExprKind::If(cond, then, els) => {
-                let cond = self.operand(*cond);
+                let cond = self.scoped_operand(*cond);
                 let then_bb = self.new_block();
                 let else_bb = self.new_block();
                 let join = self.new_block();
@@ -461,7 +630,7 @@ impl<'a> FnLowerer<'a> {
                 let exit = self.new_block();
                 self.goto(head);
                 self.switch_to(head);
-                let cond = self.operand(*cond);
+                let cond = self.scoped_operand(*cond);
                 self.terminate(Terminator::Branch {
                     cond,
                     then_bb: body_bb,
@@ -472,6 +641,7 @@ impl<'a> FnLowerer<'a> {
                     break_bb: exit,
                     continue_bb: head,
                     dest: None,
+                    scope_depth: self.scopes.len(),
                 });
                 let tmp = self.temp(Ty::UNIT);
                 self.lower_block_into(&tmp, body);
@@ -489,6 +659,7 @@ impl<'a> FnLowerer<'a> {
                     break_bb: exit,
                     continue_bb: body_bb,
                     dest: Some(dest.clone()),
+                    scope_depth: self.scopes.len(),
                 });
                 let tmp = self.temp(Ty::UNIT);
                 self.lower_block_into(&tmp, body);
@@ -502,7 +673,8 @@ impl<'a> FnLowerer<'a> {
                     .loops
                     .last()
                     .expect("`break` outside loop after type checking");
-                let (break_bb, loop_dest) = (frame.break_bb, frame.dest.clone());
+                let (break_bb, loop_dest, depth) =
+                    (frame.break_bb, frame.dest.clone(), frame.scope_depth);
                 match (value, loop_dest) {
                     (Some(v), Some(d)) => self.lower_into(&d, *v),
                     (None, Some(d)) if self.place_is_unit(&d) => self.assign_unit(&d, span),
@@ -512,14 +684,16 @@ impl<'a> FnLowerer<'a> {
                     // `break` without a value: nothing to store.
                     (None, _) => {}
                 }
+                self.drop_scopes_from(depth, span);
                 self.diverge(Terminator::Goto(break_bb));
             }
             ExprKind::Continue => {
-                let target = self
+                let frame = self
                     .loops
                     .last()
-                    .expect("`continue` outside loop after type checking")
-                    .continue_bb;
+                    .expect("`continue` outside loop after type checking");
+                let (target, depth) = (frame.continue_bb, frame.scope_depth);
+                self.drop_scopes_from(depth, span);
                 self.diverge(Terminator::Goto(target));
             }
             ExprKind::Return(value) => {
@@ -527,6 +701,7 @@ impl<'a> FnLowerer<'a> {
                     Some(v) => self.lower_into(&return_place(), *v),
                     None => self.assign_unit(&return_place(), span),
                 }
+                self.drop_scopes_from(0, span);
                 self.diverge(Terminator::Return);
             }
             ExprKind::Str(_) | ExprKind::Error => {
@@ -555,7 +730,7 @@ impl<'a> FnLowerer<'a> {
             else_bb,
         });
         self.switch_to(rhs_bb);
-        self.lower_into(dest, b);
+        self.lower_scoped(dest, b);
         self.goto(join);
         self.switch_to(short_bb);
         self.assign(dest, Rvalue::Use(Operand::bool(!is_and)), span);
```

Modify `crates/ferro_fir/src/lower/pat.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower/pat.rs b/crates/ferro_fir/src/lower/pat.rs
index 494b526..3b33b63 100644
--- a/crates/ferro_fir/src/lower/pat.rs
+++ b/crates/ferro_fir/src/lower/pat.rs
@@ -8,17 +8,21 @@
 //! Bindings are assigned bitwise (`Operand::Copy` of the matched part),
 //! even for values that aren't Copy. If a pattern binds such a value, the
 //! arm takes the scrutinee apart: once the arm is definitely taken (after
-//! its guard), a `Consume` of the scrutinee marks it as moved.
+//! its guard), the parts of the scrutinee that no binding took (its
+//! *residue*: what `_` and `..` matched) are dropped, and a `Consume` of
+//! the scrutinee marks it as moved.
 
+use ferro_diag::Span;
 use ferro_sema::LocalId;
 use ferro_syntax::ast::{self, Arm, ExprId, PatId, PatKind, PatLit};
 
-use super::FnLowerer;
+use super::{FnLowerer, ScopeKind};
 use crate::fir::*;
 
-/// Called once a guarded arm's pattern has matched, in the matched block,
-/// with the block to go to if the guard fails. It must end the block.
-type OnMatch<'k, 'a> = dyn FnMut(&mut FnLowerer<'a>, BlockId) + 'k;
+/// Called once a pattern has matched, in the matched block, with the
+/// block to go to if a guard fails and the residue of the scrutinee. It
+/// must end the block.
+type OnMatch<'k, 'a> = dyn FnMut(&mut FnLowerer<'a>, Option<BlockId>, &[Place]) + 'k;
 
 impl<'a> FnLowerer<'a> {
     pub(super) fn lower_let(&mut self, pat: PatId, init: ExprId) {
@@ -33,21 +37,60 @@ impl<'a> FnLowerer<'a> {
         // Like a one-arm `match`: a place is matched where it is.
         let place = self.place_of(init);
         // The pattern is irrefutable, so it needs no tests.
-        self.match_pat(pat, place.clone(), None);
-        self.consume_if_moving(pat, &place);
+        self.match_and_take(pat, place, None);
     }
 
-    /// Emits `Consume(place)` if `pat`, which has just matched the
-    /// scrutinee `place`, moved parts of it into bindings.
-    fn consume_if_moving(&mut self, pat: PatId, place: &Place) {
-        if self.t.moving_binding(self.m, pat).is_none() {
+    /// Whether `pat` moves parts of the scrutinee into its bindings.
+    fn is_moving(&self, pat: PatId) -> bool {
+        self.t.moving_binding(self.m, pat).is_some()
+    }
+
+    /// Tests `pat` against `place`, jumping to `fail` on mismatch, and
+    /// assigns its bindings. If the pattern moves, the scrutinee is then
+    /// taken: its residue is dropped and it is consumed. Continues in the
+    /// block where it matched.
+    fn match_and_take(&mut self, pat: PatId, place: Place, fail: Option<BlockId>) {
+        if !self.is_moving(pat) {
+            self.match_pat(pat, place, fail);
             return;
         }
+        // Each alternative of an or-pattern may leave a different residue,
+        // so each takes the scrutinee on its own path, then they join.
+        let join = self.has_or(pat).then(|| self.new_block());
+        let span = self.m.pat(pat).span;
+        let scrut = place.clone();
+        self.match_pats_then(vec![(pat, place)], fail, &mut |s, _, residue| {
+            s.take(&scrut, residue, span);
+            if let Some(join) = join {
+                s.goto(join);
+            }
+        });
+        if let Some(join) = join {
+            self.switch_to(join);
+        }
+    }
+
+    /// Whether `pat` contains an or-pattern.
+    fn has_or(&self, pat: PatId) -> bool {
+        match &self.m.pat(pat).kind {
+            PatKind::Or(_) => true,
+            PatKind::Tuple(subs) => subs.iter().any(|&p| self.has_or(p)),
+            PatKind::Variant { args, .. } => args.iter().flatten().any(|&p| self.has_or(p)),
+            PatKind::Struct { fields, .. } => fields.iter().any(|f| self.has_or(f.pat)),
+            PatKind::Wild | PatKind::Binding(_) | PatKind::Lit(_) | PatKind::Range(..) => false,
+        }
+    }
+
+    /// Takes the scrutinee `place` apart after a moving pattern matched:
+    /// drops its `residue`, then consumes it.
+    fn take(&mut self, place: &Place, residue: &[Place], span: Span) {
         assert!(
             place.proj.is_empty(),
             "sema allows moving patterns only on whole variables"
         );
-        let span = self.m.pat(pat).span;
+        for r in residue {
+            self.drop_place(r.clone(), span);
+        }
         self.push(StatementKind::Consume(place.clone()), span);
     }
 
@@ -56,26 +99,39 @@ impl<'a> FnLowerer<'a> {
         let join = self.new_block();
         for arm in arms {
             let next = self.new_block();
+            // The arm's bindings and its body's temporaries.
+            self.push_scope(ScopeKind::Vars);
             match arm.guard {
-                None => self.match_pat(arm.pat, place.clone(), Some(next)),
+                None => self.match_and_take(arm.pat, place.clone(), Some(next)),
                 Some(guard) => {
                     // The guard runs once per alternative of an or-pattern
                     // that matches; if it fails, the next alternative is
                     // tried, as in Rust. The body is lowered once.
                     let body_bb = self.new_block();
-                    self.match_pats_then(vec![(arm.pat, place.clone())], next, &mut |s, fail| {
-                        let cond = s.operand(guard);
+                    let moving = self.is_moving(arm.pat);
+                    let span = self.m.pat(arm.pat).span;
+                    let todo = vec![(arm.pat, place.clone())];
+                    self.match_pats_then(todo, Some(next), &mut |s, fail, residue| {
+                        s.scopes.last_mut().unwrap().suspended = true;
+                        let cond = s.scoped_operand(guard);
+                        s.scopes.last_mut().unwrap().suspended = false;
+                        let then_bb = if moving { s.new_block() } else { body_bb };
                         s.terminate(Terminator::Branch {
                             cond,
-                            then_bb: body_bb,
-                            else_bb: fail,
+                            then_bb,
+                            else_bb: fail.expect("a match arm can fail"),
                         });
+                        if moving {
+                            s.switch_to(then_bb);
+                            s.take(&place, residue, span);
+                            s.goto(body_bb);
+                        }
                     });
                     self.switch_to(body_bb);
                 }
             }
-            self.consume_if_moving(arm.pat, &place);
             self.lower_into(dest, arm.body);
+            self.pop_scope(self.m.expr(arm.body).span);
             self.goto(join);
             self.switch_to(next);
         }
@@ -96,9 +152,10 @@ impl<'a> FnLowerer<'a> {
         let place = self.place_of(scrut);
         let else_bb = self.new_block();
         let join = self.new_block();
-        self.match_pat(pat, place.clone(), Some(else_bb));
-        self.consume_if_moving(pat, &place);
+        self.push_scope(ScopeKind::Vars);
+        self.match_and_take(pat, place, Some(else_bb));
         self.lower_block_into(dest, then);
+        self.pop_scope(then.span);
         self.goto(join);
         self.switch_to(else_bb);
         match els {
@@ -121,24 +178,44 @@ impl<'a> FnLowerer<'a> {
         let exit = self.new_block();
         self.goto(head);
         self.switch_to(head);
+        // Each iteration has its own scrutinee temporaries and bindings,
+        // dropped at its end or when the pattern stops matching.
+        let scope_depth = self.scopes.len();
+        self.push_scope(ScopeKind::Vars);
         let place = self.place_of(scrut);
-        self.match_pat(pat, place.clone(), Some(exit));
-        self.consume_if_moving(pat, &place);
+        // When the pattern fails, only these are set.
+        let temps = self.scopes.last().unwrap().locals.clone();
+        let fail = if temps.is_empty() {
+            exit
+        } else {
+            self.new_block()
+        };
+        self.match_and_take(pat, place, Some(fail));
         self.loops.push(super::LoopFrame {
             break_bb: exit,
             continue_bb: head,
             dest: None,
+            scope_depth,
         });
         let tmp = self.temp(Ty::UNIT);
         self.lower_block_into(&tmp, body);
         self.loops.pop();
+        self.pop_scope(body.span);
         self.goto(head);
+        if !temps.is_empty() {
+            self.switch_to(fail);
+            for t in temps.into_iter().rev() {
+                self.drop_place(Place::local(t), span);
+            }
+            self.goto(exit);
+        }
         self.switch_to(exit);
         self.assign_unit(dest, span);
     }
 
-    /// The FIR local for a sema local, created on first use. The
-    /// alternatives of an or-pattern share their locals.
+    /// The FIR local for a sema local, created on first use and dropped
+    /// at the end of the innermost variable scope. The alternatives of an
+    /// or-pattern share their locals.
     fn local_for(&mut self, id: LocalId) -> Place {
         if let Some(&local) = self.local_map.get(&id) {
             return Place::local(local);
@@ -147,6 +224,7 @@ impl<'a> FnLowerer<'a> {
         let name = self.interner.get(info.name).to_string();
         let local = self.new_local(info.ty, Some(name));
         self.local_map.insert(id, local);
+        self.register(local, ScopeKind::Vars);
         Place::local(local)
     }
 
@@ -211,10 +289,22 @@ impl<'a> FnLowerer<'a> {
     /// Unlike `match_pat`, the alternatives of an or-pattern don't join:
     /// each one continues with the rest of the patterns and its own call
     /// to `on_match`, whose `fail` block tries the next alternative.
+    /// `residue` collects the parts of the scrutinee that `_` and `..`
+    /// matched, for `on_match`.
     fn match_pats_then(
+        &mut self,
+        todo: Vec<(PatId, Place)>,
+        fail: Option<BlockId>,
+        on_match: &mut OnMatch<'_, 'a>,
+    ) {
+        self.match_pats_then_with(todo, vec![], fail, on_match);
+    }
+
+    fn match_pats_then_with(
         &mut self,
         mut todo: Vec<(PatId, Place)>,
-        fail: BlockId,
+        mut residue: Vec<Place>,
+        fail: Option<BlockId>,
         on_match: &mut OnMatch<'_, 'a>,
     ) {
         while let Some((pat, place)) = todo.pop() {
@@ -225,16 +315,39 @@ impl<'a> FnLowerer<'a> {
                     let next = self.new_block();
                     let mut alt_todo = todo.clone();
                     alt_todo.push((*alt, place.clone()));
-                    self.match_pats_then(alt_todo, next, on_match);
+                    self.match_pats_then_with(alt_todo, residue.clone(), Some(next), on_match);
                     self.switch_to(next);
                 }
                 todo.push((*last, place));
                 continue;
             }
-            let subs = self.match_head(pat, place, Some(fail));
+            self.residue(pat, &place, &mut residue);
+            let subs = self.match_head(pat, place, fail);
             todo.extend(subs.into_iter().rev());
         }
-        on_match(self, fail);
+        on_match(self, fail, &residue);
+    }
+
+    /// Adds the parts of `place` that the head of `pat` matches without
+    /// binding and that need dropping: all of it for `_`, the fields left
+    /// out by `..`.
+    fn residue(&self, pat: PatId, place: &Place, out: &mut Vec<Place>) {
+        let ty = self.place_ty(place);
+        match &self.m.pat(pat).kind {
+            PatKind::Wild if self.t.tcx.needs_drop(ty) => out.push(place.clone()),
+            PatKind::Struct {
+                fields, rest: true, ..
+            } => {
+                let (_, def) = self.t.tcx.adt_of(ty).expect("struct pattern on a struct");
+                for (i, fd) in def.fields().iter().enumerate() {
+                    if self.t.tcx.needs_drop(fd.ty) && !fields.iter().any(|f| f.name.sym == fd.sym)
+                    {
+                        out.push(place.project(Proj::Field(i as u32)));
+                    }
+                }
+            }
+            _ => {}
+        }
     }
 
     /// `place`, dereferenced as far as `pat` matches through references,
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index aaed022..f46bbf3 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -58,6 +58,8 @@ fn rvalue(m: &FirModule, rv: &Rvalue) -> String {
         }
         Rvalue::Discriminant(p) => format!("discriminant({})", place(p)),
         Rvalue::Clone(p) => format!("clone({})", place(p)),
+        Rvalue::BoxNew(op) => format!("box_new({})", operand(op)),
+        Rvalue::BoxInner(op) => format!("box_inner({})", operand(op)),
         Rvalue::Use(op) => operand(op),
         Rvalue::Binary(op, a, b) => format!("{} {} {}", operand(a), op.as_str(), operand(b)),
         Rvalue::Unary(op, a) => format!("{}{}", op.as_str(), operand(a)),
@@ -92,6 +94,10 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
                     writeln!(out, "    {} = {}", place(p), rvalue(m, rv))
                 }
                 StatementKind::Consume(p) => writeln!(out, "    consume {}", place(p)),
+                StatementKind::Drop { place: p, flag } => match flag {
+                    None => writeln!(out, "    drop {}", place(p)),
+                    Some(f) => writeln!(out, "    drop {} if _{}", place(p), f.0),
+                },
             };
         }
         let term = match &bb.term {
@@ -518,6 +524,55 @@ fn f(_1: P, _2: (P, i64)) -> P {
         assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
     }
 
+    #[test]
+    fn boxes_and_drops() {
+        let src = "fn f(b: Box[int], t: (Box[int], Box[int])) -> int {
+    var c = Box.new(*b + 1)
+    *c = 5
+    c = Box.new(6)
+    let (x, _) = t
+    Box.into_inner(x)
+}
+fn main() {}";
+        // Lowering drops every local that needs it at the end of its
+        // scope, and the old value before an assignment; the residue `t.1`
+        // is dropped before `t` is consumed. Drop elaboration (in
+        // `ferro_borrowck`) later removes the drops of moved values.
+        let m = lower(src);
+        let expected = "\
+fn f(_1: Box[i64], _2: (Box[i64], Box[i64])) -> i64 {
+    let _3: Box[i64] // c
+    let _4: i64
+    let _5: i64
+    let _6: ()
+    let _7: ()
+    let _8: Box[i64]
+    let _9: Box[i64] // x
+  bb0:
+    _5 = (*_1)
+    _4 = _5 + 1
+    _3 = box_new(_4)
+    (*_3) = 5
+    _6 = ()
+    _8 = box_new(6)
+    drop _3
+    _3 = move _8
+    _7 = ()
+    drop _8
+    _9 = _2.0
+    drop _2.1
+    consume _2
+    _0 = box_inner(move _9)
+    drop _9
+    drop _3
+    drop _2
+    drop _1
+    return
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[0]), expected);
+    }
+
     #[test]
     fn loop_with_break_value() {
         let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index d566bef..e903098 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -35,6 +35,7 @@ impl Validator<'_> {
         if f.blocks.is_empty() {
             return Err("no basic blocks".into());
         }
+        self.call_targets()?;
         for (i, bb) in f.blocks.iter().enumerate() {
             for s in &bb.stmts {
                 self.statement(s).map_err(|e| format!("bb{i}: {e}"))?;
@@ -45,6 +46,33 @@ impl Validator<'_> {
         Ok(())
     }
 
+    /// The block a call returns to must have the call as its only
+    /// predecessor: drop elaboration sets drop flags for the call's
+    /// destination at its start.
+    fn call_targets(&self) -> Result<(), String> {
+        let mut preds = vec![0usize; self.f.blocks.len()];
+        for bb in &self.f.blocks {
+            for s in bb.term.successors() {
+                if let Some(n) = preds.get_mut(s.0 as usize) {
+                    *n += 1;
+                }
+            }
+        }
+        for (i, bb) in self.f.blocks.iter().enumerate() {
+            if let Terminator::Call {
+                target: Some(t), ..
+            } = bb.term
+                && preds.get(t.0 as usize).is_some_and(|&n| n != 1)
+            {
+                return Err(format!(
+                    "bb{i}: call returns to bb{}, which has other predecessors",
+                    t.0
+                ));
+            }
+        }
+        Ok(())
+    }
+
     fn ty_name(&self, ty: Ty) -> String {
         self.m.tcx.display(ty)
     }
@@ -155,6 +183,18 @@ impl Validator<'_> {
                 Ok(*ty)
             }
             Rvalue::Clone(place) => self.place_ty(place),
+            Rvalue::BoxNew(op) => {
+                let inner = self.operand_ty(op)?;
+                self.m.tcx.lookup(&TyKind::Box(inner)).ok_or_else(|| {
+                    format!("box type of `{}` was never interned", self.ty_name(inner))
+                })
+            }
+            Rvalue::BoxInner(op) => {
+                let ty = self.operand_ty(op)?;
+                self.m.tcx.box_inner(ty).ok_or_else(|| {
+                    format!("contents of `{}`, which is not a box", self.ty_name(ty))
+                })
+            }
             Rvalue::Discriminant(place) => {
                 let ty = self.place_ty(place)?;
                 match self.m.tcx.adt_of(ty) {
@@ -214,6 +254,21 @@ impl Validator<'_> {
                 self.whole_local("consume", place)?;
                 return self.place_ty(place).map(|_| ());
             }
+            StatementKind::Drop { place, flag } => {
+                let ty = self.place_ty(place)?;
+                if !self.m.tcx.needs_drop(ty) {
+                    return Err(format!(
+                        "drop of `{}`, whose type `{}` needs no drop",
+                        crate::pretty::place(place),
+                        self.ty_name(ty)
+                    ));
+                }
+                if let Some(f) = flag {
+                    let flag_ty = self.place_ty(&Place::local(*f))?;
+                    self.expect_ty("drop flag", flag_ty, Ty::BOOL)?;
+                }
+                return Ok(());
+            }
         };
         let place_ty = self.place_ty(place)?;
         let rv_ty = self.rvalue_ty(rv)?;
@@ -427,6 +482,76 @@ mod tests {
         );
     }
 
+    #[test]
+    fn checks_boxes_and_drops() {
+        // `_2: Box[i64]`, `_3: bool`.
+        let mut m = module(unit_fn(vec![], Terminator::Return));
+        let box_ty = m.tcx.intern(TyKind::Box(Ty::I64));
+        let f = &mut m.fns[0];
+        for ty in [box_ty, Ty::BOOL] {
+            f.locals.push(LocalDecl { ty, name: None });
+        }
+        let b = Place::local(Local(2));
+        let drop = |place: Place, flag: Option<Local>| Statement {
+            kind: StatementKind::Drop { place, flag },
+            span: Span::new(0, 0),
+        };
+        f.blocks[0].stmts = vec![
+            assign(2, Rvalue::BoxNew(Operand::Copy(Place::local(Local(1))))),
+            assign(1, Rvalue::Use(Operand::Copy(b.project(Proj::Deref)))),
+            drop(b.clone(), Some(Local(3))),
+            assign(2, Rvalue::BoxNew(Operand::Const(Const::Int(1), Ty::I64))),
+            assign(1, Rvalue::BoxInner(Operand::Move(b.clone()))),
+        ];
+        assert_eq!(validate(&m), Ok(()));
+        m.fns[0].blocks[0].stmts = vec![drop(Place::local(Local(1)), None)];
+        assert_eq!(
+            validate(&m),
+            Err("invalid FIR in `main`: bb0: drop of `_1`, whose type `i64` needs no drop".into())
+        );
+        m.fns[0].blocks[0].stmts = vec![drop(b.clone(), Some(Local(1)))];
+        assert_eq!(
+            validate(&m),
+            Err("invalid FIR in `main`: bb0: drop flag has type `i64`, expected `bool`".into())
+        );
+        m.fns[0].blocks[0].stmts = vec![assign(
+            1,
+            Rvalue::BoxInner(Operand::Copy(Place::local(Local(1)))),
+        )];
+        assert_eq!(
+            validate(&m),
+            Err("invalid FIR in `main`: bb0: contents of `i64`, which is not a box".into())
+        );
+    }
+
+    #[test]
+    fn call_targets_have_one_predecessor() {
+        let mut f = unit_fn(vec![], Terminator::Return);
+        f.blocks = vec![
+            BasicBlock {
+                stmts: vec![],
+                term: Terminator::Call {
+                    callee: Callee::Fn(0),
+                    args: vec![],
+                    dest: Place::local(Local(0)),
+                    target: Some(BlockId(1)),
+                    span: Span::new(0, 0),
+                },
+            },
+            BasicBlock {
+                stmts: vec![],
+                term: Terminator::Goto(BlockId(1)),
+            },
+        ];
+        assert_eq!(
+            validate(&module(f)),
+            Err(
+                "invalid FIR in `main`: bb0: call returns to bb1, which has other predecessors"
+                    .into()
+            )
+        );
+    }
+
     #[test]
     fn checks_references() {
         // `_2: &mut i64`; `_2 = &mut _1` then `*_2 = 5` is fine.
```

Modify `crates/ferro_runtime/c/ferro_rt.c`:

```diff
diff --git a/crates/ferro_runtime/c/ferro_rt.c b/crates/ferro_runtime/c/ferro_rt.c
index 5d35704..6364230 100644
--- a/crates/ferro_runtime/c/ferro_rt.c
+++ b/crates/ferro_runtime/c/ferro_rt.c
@@ -7,9 +7,24 @@
 void ferro_panic(const char *msg, const char *loc) {
     fflush(stdout);
     fprintf(stderr, "panic at %s: %s\n", loc, msg);
-    exit(101);
+    fflush(stderr);
+    _Exit(101);
 }
 
+void *ferro_alloc(size_t size) {
+    /* malloc(0) may return NULL; every allocation gets at least a byte. */
+    void *p = malloc(size == 0 ? 1 : size);
+    if (p == NULL) {
+        fflush(stdout);
+        fputs("panic: out of memory\n", stderr);
+        fflush(stderr);
+        _Exit(101);
+    }
+    return p;
+}
+
+void ferro_free(void *p) { free(p); }
+
 void ferro_write_str(FILE *f, const char *s, size_t len) { fwrite(s, 1, len, f); }
 
 void ferro_write_i64(FILE *f, int64_t v) { fprintf(f, "%" PRId64, v); }
```

Modify `crates/ferro_runtime/c/ferro_rt.h`:

```diff
diff --git a/crates/ferro_runtime/c/ferro_rt.h b/crates/ferro_runtime/c/ferro_rt.h
index 40392b8..f670c61 100644
--- a/crates/ferro_runtime/c/ferro_rt.h
+++ b/crates/ferro_runtime/c/ferro_rt.h
@@ -19,7 +19,13 @@
 
 typedef uint8_t ferro_unit;
 
+/* Prints the panic message and exits with status 101. It skips atexit
+ * handlers (_Exit), so leak checkers don't report the values a panic
+ * abandons. */
 _Noreturn void ferro_panic(const char *msg, const char *loc);
+/* Memory for boxes. ferro_alloc panics when memory runs out. */
+void *ferro_alloc(size_t size);
+void ferro_free(void *p);
 void ferro_write_str(FILE *f, const char *s, size_t len);
 void ferro_write_i64(FILE *f, int64_t v);
 void ferro_write_u64(FILE *f, uint64_t v);
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 46c2758..38fffc3 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -128,19 +128,67 @@ impl Checker<'_> {
                     Ty::ERROR
                 }
             },
-            &TypeExprKind::Named(sym) => match self
-                .type_by_name
-                .get(&sym)
-                .copied()
-                .or_else(|| primitive_type(self.name(sym)))
-            {
-                Some(ty) => ty,
-                None => {
-                    let msg = format!("cannot find type `{}` in this scope", self.name(sym));
-                    self.err(Diagnostic::error("E0204", msg).primary(t.span, "not found"));
-                    Ty::ERROR
+            &TypeExprKind::Named(sym) if self.name(sym) == "Box" => {
+                self.err(
+                    Diagnostic::error("E0236", "missing type argument for `Box`")
+                        .primary(t.span, "expected 1 type argument")
+                        .hint("say what the box holds, e.g. `Box[int]`"),
+                );
+                Ty::ERROR
+            }
+            &TypeExprKind::Named(sym) => self.resolve_type_name(sym, t.span),
+            TypeExprKind::Generic(name, args) if self.name(name.sym) == "Box" => {
+                if args.len() != 1 {
+                    let msg = format!(
+                        "`Box` takes 1 type argument but {} were supplied",
+                        args.len()
+                    );
+                    self.err(
+                        Diagnostic::error("E0236", msg)
+                            .primary(t.span, "expected 1 type argument")
+                            .hint("say what the box holds, e.g. `Box[int]`"),
+                    );
+                    return Ty::ERROR;
                 }
-            },
+                let inner = self.resolve_type(&args[0]);
+                if inner == Ty::ERROR {
+                    return Ty::ERROR;
+                }
+                self.t.tcx.intern(TyKind::Box(inner))
+            }
+            TypeExprKind::Generic(name, args) => {
+                let ty = self.resolve_type_name(name.sym, name.span);
+                for a in args {
+                    self.resolve_type(a);
+                }
+                if ty != Ty::ERROR {
+                    let msg = format!("type `{}` takes no type arguments", self.ty_name(ty));
+                    self.err(
+                        Diagnostic::error("E0236", msg)
+                            .primary(t.span, "unexpected type arguments")
+                            .hint(format!("write just `{}`", self.ty_name(ty))),
+                    );
+                }
+                Ty::ERROR
+            }
+        }
+    }
+
+    /// The type named `sym`, a user-defined or built-in scalar type
+    /// (E0204 if there is none).
+    fn resolve_type_name(&mut self, sym: Symbol, span: Span) -> Ty {
+        match self
+            .type_by_name
+            .get(&sym)
+            .copied()
+            .or_else(|| primitive_type(self.name(sym)))
+        {
+            Some(ty) => ty,
+            None => {
+                let msg = format!("cannot find type `{}` in this scope", self.name(sym));
+                self.err(Diagnostic::error("E0204", msg).primary(span, "not found"));
+                Ty::ERROR
+            }
         }
     }
 
@@ -166,7 +214,7 @@ impl Checker<'_> {
                 Item::Enum(en) => (en.name, AdtKind::Enum(vec![])),
                 Item::Fn(_) | Item::Impl(_) => continue,
             };
-            if primitive_type(self.name(name.sym)).is_some() {
+            if is_builtin_type_name(self.name(name.sym)) {
                 let msg = format!("the name `{}` is a built-in type", self.name(name.sym));
                 self.err(
                     Diagnostic::error("E0212", msg)
@@ -209,11 +257,15 @@ impl Checker<'_> {
             let (id, def) = self.t.tcx.adt_of(*ty).unwrap();
             if self.contains_adt(*ty, id, &mut vec![]) {
                 let msg = format!("recursive type `{}` has infinite size", def.name);
+                let hint = format!(
+                    "a type can't contain itself directly; hold the inner value in a box: `Box[{}]`",
+                    def.name
+                );
                 let span = def.span;
                 self.err(
                     Diagnostic::error("E0229", msg)
                         .primary(span, "recursive without indirection")
-                        .hint("a type can't contain itself directly; `Box[T]` (coming with ownership) will allow this"),
+                        .hint(hint),
                 );
             }
         }
@@ -320,7 +372,7 @@ impl Checker<'_> {
             Some(&ty) => ty,
             None => {
                 let name = self.name(imp.ty.sym).to_string();
-                let (code, msg) = if primitive_type(&name).is_some() {
+                let (code, msg) = if is_builtin_type_name(&name) {
                     (
                         "E0230",
                         format!("cannot define methods for the built-in type `{name}`"),
@@ -574,6 +626,11 @@ impl Checker<'_> {
     }
 }
 
+/// True for the names of built-in types: the scalars and `Box`.
+pub(crate) fn is_builtin_type_name(name: &str) -> bool {
+    primitive_type(name).is_some() || name == "Box"
+}
+
 /// The built-in scalar types by name. `int` and `uint` are other names for
 /// `i64` and `u64`.
 pub(crate) fn primitive_type(name: &str) -> Option<Ty> {
@@ -1233,6 +1290,59 @@ type L struct { a: P, b: P }
         );
     }
 
+    #[test]
+    fn boxes() {
+        // Recursive types through a box, auto-deref, `*b`, the expected
+        // type flowing into `Box.new`, and deep `.clone()`.
+        ok("type L enum { Cons(v: int, next: Box[L]), Nil }
+type P struct { x: int }
+impl P {
+ fn get(&self) -> int { self.x }
+ fn bump(&mut self) { self.x += 1 }
+}
+fn f(r: &mut Box[P], l: L) -> Box[L] {
+ var b: Box[u8] = Box.new(1)
+ *b += 1
+ r.x = r.get() + 1
+ r.bump()
+ let c: Box[P] = r.clone()
+ let n: u8 = Box.into_inner(b)
+ Box.new(L.Cons(c.x + n.as_int(), Box.new(l)))
+}
+fn main() {}");
+        assert_eq!(body_codes("let b: Box = Box.new(1)"), ["E0236"]);
+        assert_eq!(body_codes("let b: Box[int, int] = Box.new(1)"), ["E0236"]);
+        assert_eq!(body_codes("let b: bool[int] = true"), ["E0236"]);
+        assert_eq!(body_codes("let b: Nope[int] = true"), ["E0204"]);
+        assert_eq!(body_codes("let b: Box[&int] = Box.new(1)"), ["E0310"]);
+        assert_eq!(body_codes("let b = Box.new(&1)"), ["E0310"]);
+        assert_eq!(body_codes("let b = Box.new(1)\n*b = 2"), ["E0208"]);
+        assert_eq!(body_codes("let n = Box.into_inner(1)"), ["E0202"]);
+        assert_eq!(body_codes("let n = Box.new()"), ["E0203"]);
+        assert_eq!(body_codes("let n = Box.open(1)"), ["E0225"]);
+        assert_eq!(codes("type Box struct {}\nfn main() {}"), ["E0212"]);
+        assert_eq!(codes("impl Box {}\nfn main() {}"), ["E0230"]);
+        // Patterns don't look into boxes.
+        assert_eq!(
+            codes("type E enum { A, B }\nfn f(b: Box[E]) { match b { E.A => {} } }\nfn main() {}"),
+            ["E0202"]
+        );
+        // Copy contents are copied out; anything else would be moved out
+        // of the box.
+        let with_p = |body: &str| {
+            codes(&format!(
+                "type P struct {{ x: int, b: Box[int] }}\nfn f(p: Box[P]) {{\n{body}\n}}\nfn main() {{}}"
+            ))
+        };
+        assert_eq!(
+            with_p("let x = p.x + *p.b\nlet y = (*p).x"),
+            Vec::<&str>::new()
+        );
+        assert_eq!(with_p("let q = *p"), ["E0306"]);
+        assert_eq!(with_p("let b = p.b"), ["E0306"]);
+        assert_eq!(with_p("let b = Box.into_inner(p)"), Vec::<&str>::new());
+    }
+
     #[test]
     fn impl_errors() {
         assert_eq!(codes("impl Nope {}\nfn main() {}"), ["E0204"]);
```

Modify `crates/ferro_sema/src/exhaust.rs`:

```diff
diff --git a/crates/ferro_sema/src/exhaust.rs b/crates/ferro_sema/src/exhaust.rs
index a3c2378..15a5317 100644
--- a/crates/ferro_sema/src/exhaust.rs
+++ b/crates/ferro_sema/src/exhaust.rs
@@ -142,7 +142,10 @@ impl Cx<'_> {
             }
             TyKind::Adt(_) | TyKind::Tuple(_) | TyKind::Unit => vec![Ctor::Single],
             TyKind::Never => vec![],
-            TyKind::Float(_) | TyKind::Ref(..) | TyKind::Error => vec![Ctor::Opaque],
+            // Patterns don't look into boxes: only `_` and bindings match one.
+            TyKind::Float(_) | TyKind::Ref(..) | TyKind::Box(_) | TyKind::Error => {
+                vec![Ctor::Opaque]
+            }
         }
     }
 
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index c249f95..d7d2d64 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -87,7 +87,9 @@ impl Checker<'_> {
             ExprKind::Binary(op, a, b) => self.binary(e, *op, *a, *b, expected),
             ExprKind::Assign(op, lhs, rhs) => self.assign(*op, *lhs, *rhs),
             ExprKind::Call(callee, args) => self.call(e, *callee, args, expected),
-            ExprKind::MethodCall(recv, name, args) => self.method_call(e, *recv, *name, args),
+            ExprKind::MethodCall(recv, name, args) => {
+                self.method_call(e, *recv, *name, args, expected)
+            }
             ExprKind::Tuple(elems) => {
                 let hints: Vec<Option<Ty>> = match expected.and_then(|t| self.t.tcx.tuple_elems(t))
                 {
@@ -427,6 +429,10 @@ impl Checker<'_> {
             }
             ExprKind::Deref(base) => match self.t.tcx.pointee(self.t.ty(*base)) {
                 Some((_, mutable)) => PlaceMut::BehindRef(mutable),
+                // A box's contents belong to the box.
+                None if self.t.tcx.box_inner(self.t.ty(*base)).is_some() => {
+                    self.place_mutability(*base)
+                }
                 None => PlaceMut::NotPlace,
             },
             _ => PlaceMut::NotPlace,
@@ -504,21 +510,22 @@ impl Checker<'_> {
         self.t.tcx.intern(TyKind::Ref(mutable, ty))
     }
 
-    /// `*a`: the value `a` points to (E0219 if `a` isn't a reference).
+    /// `*a`: the value `a` points to, or the contents of box `a` (E0219
+    /// for other types).
     fn deref_expr(&mut self, e: ExprId, a: ExprId) -> Ty {
         let ty = self.expr(a);
         if matches!(ty, Ty::ERROR | Ty::NEVER) {
             return ty;
         }
-        match self.t.tcx.pointee(ty) {
-            Some((inner, _)) => inner,
+        match self.t.tcx.deref_target(ty) {
+            Some(inner) => inner,
             None => {
                 let span = self.span(e);
                 let msg = format!("type `{}` cannot be dereferenced", self.ty_name(ty));
                 self.err(
                     Diagnostic::error("E0219", msg)
-                        .primary(span, "`*` needs a reference")
-                        .hint("only `&T` and `&mut T` values can be dereferenced"),
+                        .primary(span, "`*` needs a reference or a box")
+                        .hint("only `&T`, `&mut T` and `Box[T]` values can be dereferenced"),
                 );
                 Ty::ERROR
             }
@@ -937,7 +944,18 @@ impl Checker<'_> {
         self.type_by_name.get(&sym).copied()
     }
 
-    fn method_call(&mut self, e: ExprId, recv: ExprId, name: Ident, args: &[ExprId]) -> Ty {
+    fn method_call(
+        &mut self,
+        e: ExprId,
+        recv: ExprId,
+        name: Ident,
+        args: &[ExprId],
+        expected: Option<Ty>,
+    ) -> Ty {
+        if self.is_box_name(recv) {
+            self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
+            return self.box_call(e, name, args, expected);
+        }
         if let Some(owner) = self.type_name_expr(recv) {
             // On an enum, a name that isn't an associated function is a
             // variant (and E0234 if it doesn't exist either).
@@ -957,7 +975,10 @@ impl Checker<'_> {
         }
         let method = self.name(name.sym).to_string();
         let self_ty = self.t.tcx.auto_deref(recv_ty);
-        if let Some(&id) = self.methods.get(&(self_ty, name.sym)) {
+        // A box is cloned as a whole, with its contents, as in Rust.
+        let clone_ty = self.t.tcx.strip_refs(recv_ty);
+        let clones_box = method == "clone" && self.t.tcx.box_inner(clone_ty).is_some();
+        if !clones_box && let Some(&id) = self.methods.get(&(self_ty, name.sym)) {
             let info = self.t.fn_info(id).clone();
             let Some(receiver) = info.receiver else {
                 self.check_args_only(args);
@@ -981,7 +1002,7 @@ impl Checker<'_> {
         if method == "clone" {
             self.check_call_args(e, "method `clone`", &[], args);
             self.t.method.insert(e, MethodRes::Clone);
-            return self_ty;
+            return clone_ty;
         }
         if let Some(target) = method
             .strip_prefix("as_")
@@ -1009,6 +1030,71 @@ impl Checker<'_> {
         Ty::ERROR
     }
 
+    /// True if `e` is the name `Box` (and not a variable called `Box`).
+    fn is_box_name(&self, e: ExprId) -> bool {
+        let ExprKind::Name(sym) = self.m.expr(e).kind else {
+            return false;
+        };
+        self.name(sym) == "Box" && !self.scopes.iter().any(|s| s.contains_key(&sym))
+    }
+
+    /// `Box.new(x)` or `Box.into_inner(b)`. The expected type flows into
+    /// the argument: `let b: Box[u8] = Box.new(1)` boxes a `u8`.
+    fn box_call(&mut self, e: ExprId, name: Ident, args: &[ExprId], expected: Option<Ty>) -> Ty {
+        let method = self.name(name.sym).to_string();
+        let (res, hint) = match method.as_str() {
+            "new" => (
+                MethodRes::BoxNew,
+                expected.and_then(|t| self.t.tcx.box_inner(t)),
+            ),
+            "into_inner" => (
+                MethodRes::BoxInner,
+                expected
+                    .filter(|t| !matches!(*t, Ty::ERROR | Ty::NEVER))
+                    .map(|t| self.t.tcx.intern(TyKind::Box(t))),
+            ),
+            _ => {
+                self.check_args_only(args);
+                let msg = format!("no associated function named `{method}` found for type `Box`");
+                self.err(
+                    Diagnostic::error("E0225", msg)
+                        .primary(name.span, "not found")
+                        .hint("`Box` has `Box.new(value)` and `Box.into_inner(box)`"),
+                );
+                return Ty::ERROR;
+            }
+        };
+        if args.len() != 1 {
+            self.check_args_only(args);
+            let msg = format!(
+                "function `Box.{method}` takes 1 argument(s) but {} were supplied",
+                args.len()
+            );
+            let span = self.span(e);
+            self.err(Diagnostic::error("E0203", msg).primary(span, ""));
+            return Ty::ERROR;
+        }
+        let ty = self.expr_with(args[0], hint);
+        if ty == Ty::ERROR {
+            return Ty::ERROR;
+        }
+        self.t.method.insert(e, res);
+        match res {
+            MethodRes::BoxNew => self.t.tcx.intern(TyKind::Box(ty)),
+            _ => match self.t.tcx.box_inner(ty) {
+                Some(inner) => inner,
+                None if ty == Ty::NEVER => Ty::NEVER,
+                None => {
+                    self.t.method.remove(&e);
+                    let span = self.span(args[0]);
+                    let msg = format!("expected `Box[_]`, found `{}`", self.ty_name(ty));
+                    self.err(Diagnostic::error("E0202", "mismatched types").primary(span, msg));
+                    Ty::ERROR
+                }
+            },
+        }
+    }
+
     /// `Type.f(args)`: an associated function call.
     fn assoc_call(
         &mut self,
```

Modify `crates/ferro_sema/src/own.rs`:

```diff
diff --git a/crates/ferro_sema/src/own.rs b/crates/ferro_sema/src/own.rs
index 887b42f..dbdf136 100644
--- a/crates/ferro_sema/src/own.rs
+++ b/crates/ferro_sema/src/own.rs
@@ -67,6 +67,13 @@ impl Checker<'_> {
                 }
                 ok
             }
+            TypeExprKind::Generic(_, args) => {
+                let mut ok = true;
+                for a in args {
+                    ok &= self.reject_ref_types(a, "a box can't hold a reference");
+                }
+                ok
+            }
             TypeExprKind::Named(_) | TypeExprKind::Unit => true,
         }
     }
@@ -329,6 +336,23 @@ impl MoveCheck<'_, '_> {
                     Diagnostic::error("E0305", msg)
                         .primary(span, format!("moves a `{ty}` out of a borrowed value"))
                         .hint(borrow_hint(&text, suggest_ref_match))
+                } else if let ExprKind::Deref(base) = self.cx.m.expr(e).kind
+                    && self.rooted_in_variable(e)
+                {
+                    let base_text = self.cx.place_text(base);
+                    let msg = format!("cannot move `{text}` out of the box `{base_text}`");
+                    let hint = if suggest_ref_match {
+                        format!(
+                            "match on `&{text}` to bind references instead, or on `Box.into_inner({base_text})` to take the value out"
+                        )
+                    } else {
+                        format!(
+                            "take the value out with `Box.into_inner({base_text})`, or copy it with `({text}).clone()`"
+                        )
+                    };
+                    Diagnostic::error("E0306", msg)
+                        .primary(span, format!("moves a `{ty}` out of a box"))
+                        .hint(hint)
                 } else if !self.rooted_in_variable(e) {
                     Diagnostic::error("E0306", "cannot move a field out of a temporary value")
                         .primary(span, format!("moves a `{ty}` out of a field"))
@@ -373,13 +397,17 @@ impl MoveCheck<'_, '_> {
     }
 
     /// Whether the place `e` is reached through a reference (`*r`, or a
-    /// field reached by auto-deref).
+    /// field reached by auto-deref). Boxes are owned, so going through
+    /// one doesn't count.
     fn through_ref(&self, e: ExprId) -> bool {
         match &self.cx.m.expr(e).kind {
             ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) => {
+                let tcx = &self.cx.t.tcx;
+                tcx.deref_mutability(self.cx.t.ty(*base)).is_some() || self.through_ref(*base)
+            }
+            ExprKind::Deref(base) => {
                 self.cx.t.tcx.pointee(self.cx.t.ty(*base)).is_some() || self.through_ref(*base)
             }
-            ExprKind::Deref(_) => true,
             _ => false,
         }
     }
@@ -501,27 +529,33 @@ impl MoveCheck<'_, '_> {
         }
     }
 
-    /// The receiver of a method that takes `self` by value is moved; a
-    /// receiver that is a reference would be moved out of (E0305).
+    /// The receiver of a method that takes `self` by value is moved. A
+    /// receiver that is a reference would be moved out of (E0305), and
+    /// one that is a box would have its contents moved out (E0306).
     fn by_value_receiver(&mut self, recv: ExprId, method: Ident) {
+        let tcx = &self.cx.t.tcx;
         let recv_ty = self.cx.t.ty(recv);
-        if self.cx.t.tcx.pointee(recv_ty).is_none() {
+        if tcx.deref_target(recv_ty).is_none() {
             self.consumed(recv);
             return;
         }
+        let behind_ref = tcx.deref_mutability(recv_ty).is_some();
         let recv_text = self.cx.place_text(recv);
-        let text = format!("*{recv_text}");
-        let msg = format!("cannot move out of `{text}`, which is behind a reference");
-        let label = format!("`{}` takes `self` by value", self.cx.name(method.sym));
+        let method = self.cx.name(method.sym).to_string();
+        let label = format!("`{method}` takes `self` by value");
         let span = self.cx.span(recv);
-        self.cx.err(
-            Diagnostic::error("E0305", msg)
-                .primary(span, label)
-                .hint(format!(
-                    "call it on a copy: `{recv_text}.clone().{}(...)`",
-                    self.cx.name(method.sym)
-                )),
-        );
+        let d = if behind_ref {
+            let msg = format!("cannot move out of `*{recv_text}`, which is behind a reference");
+            Diagnostic::error("E0305", msg).hint(format!(
+                "call it on a copy: `{recv_text}.clone().{method}(...)`"
+            ))
+        } else {
+            let msg = format!("cannot move `*{recv_text}` out of the box `{recv_text}`");
+            Diagnostic::error("E0306", msg).hint(format!(
+                "take the value out first: `Box.into_inner({recv_text}).{method}(...)`"
+            ))
+        };
+        self.cx.err(d.primary(span, label));
         self.visit(recv);
     }
 
```

Modify `crates/ferro_sema/src/own/alias.rs`:

```diff
diff --git a/crates/ferro_sema/src/own/alias.rs b/crates/ferro_sema/src/own/alias.rs
index e17b674..6596c35 100644
--- a/crates/ferro_sema/src/own/alias.rs
+++ b/crates/ferro_sema/src/own/alias.rs
@@ -147,17 +147,18 @@ impl Checker<'_> {
         }
     }
 
-    /// The path of the place `e` with every reference on it followed: the
-    /// place that a field access or a method receiver really uses.
+    /// The path of the place `e` with every reference and box on it
+    /// followed: the place that a field access or a method receiver
+    /// really uses.
     fn auto_deref_path(&self, e: ExprId) -> Option<Path> {
         Some(self.path_of(e)?.deref(self.ref_levels(e)))
     }
 
-    /// How many references the type of `e` goes through.
+    /// How many references and boxes the type of `e` goes through.
     fn ref_levels(&self, e: ExprId) -> usize {
         let mut ty = self.t.ty(e);
         let mut n = 0;
-        while let Some((inner, _)) = self.t.tcx.pointee(ty) {
+        while let Some(inner) = self.t.tcx.deref_target(ty) {
             ty = inner;
             n += 1;
         }
@@ -437,7 +438,7 @@ impl<'c, 'a> Uses<'c, 'a> {
             Some(MethodRes::Clone) => self.receiver(recv, Access::Shared, name),
             Some(MethodRes::Cast(_)) => self.value(recv),
             // The receiver is a type name.
-            Some(MethodRes::Assoc(_)) | None => {}
+            Some(MethodRes::Assoc(_) | MethodRes::BoxNew | MethodRes::BoxInner) | None => {}
         }
     }
 }
```

Modify `crates/ferro_sema/src/pat.rs`:

```diff
diff --git a/crates/ferro_sema/src/pat.rs b/crates/ferro_sema/src/pat.rs
index e7d2a6f..ac30562 100644
--- a/crates/ferro_sema/src/pat.rs
+++ b/crates/ferro_sema/src/pat.rs
@@ -48,7 +48,7 @@ impl Checker<'_> {
         // A bare name is a unit variant if the (dereferenced) type is an
         // enum with a variant of that name.
         let unit_variant = match kind {
-            PatKind::Binding(name) => self.variant_of(self.t.tcx.auto_deref(ty), name.sym),
+            PatKind::Binding(name) => self.variant_of(self.t.tcx.strip_refs(ty), name.sym),
             _ => None,
         };
         let structural =
@@ -75,7 +75,7 @@ impl Checker<'_> {
                     let scrut_is_enum = self
                         .t
                         .tcx
-                        .adt_of(self.t.tcx.auto_deref(ty))
+                        .adt_of(self.t.tcx.strip_refs(ty))
                         .is_some_and(|(_, d)| d.is_enum());
                     if let Some(def) = self
                         .t
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index 804c1ba..150ef8a 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -65,8 +65,14 @@ pub enum MethodRes {
     /// `Type.f(args)`: an associated function (no receiver).
     Assoc(FnId),
     /// `x.clone()` on a type without its own `clone` method: a copy of
-    /// the receiver, which is borrowed (through any references).
+    /// the receiver, which is borrowed (through any references). A box is
+    /// cloned with its contents.
     Clone,
+    /// `Box.new(x)`: moves `x` into a new box.
+    BoxNew,
+    /// `Box.into_inner(b)`: moves the contents out of box `b` and frees
+    /// the box.
+    BoxInner,
 }
 
 #[derive(Clone, Debug)]
```

Modify `crates/ferro_sema/src/ty.rs`:

```diff
diff --git a/crates/ferro_sema/src/ty.rs b/crates/ferro_sema/src/ty.rs
index 8eba7fc..6b720d4 100644
--- a/crates/ferro_sema/src/ty.rs
+++ b/crates/ferro_sema/src/ty.rs
@@ -112,6 +112,9 @@ pub enum TyKind {
     /// `&T` (`false`) or `&mut T` (`true`). References are values, but
     /// they may only live in parameters and pattern bindings (E0310).
     Ref(bool, Ty),
+    /// `Box[T]`: a `T` on the heap, owned by the box. It is freed when the
+    /// box is dropped.
+    Box(Ty),
     Never,
     Error,
 }
@@ -298,9 +301,34 @@ impl TyCtx {
         }
     }
 
-    /// `ty` with every level of reference removed: field access and
-    /// method calls look through any number of references.
+    /// For `Box[T]`, the contents type `T`; otherwise `None`.
+    pub fn box_inner(&self, ty: Ty) -> Option<Ty> {
+        match self.kind(ty) {
+            TyKind::Box(inner) => Some(*inner),
+            _ => None,
+        }
+    }
+
+    /// What `*v` is for a value `v` of type `ty`: the pointee of a
+    /// reference or the contents of a box.
+    pub fn deref_target(&self, ty: Ty) -> Option<Ty> {
+        self.pointee(ty)
+            .map(|(t, _)| t)
+            .or_else(|| self.box_inner(ty))
+    }
+
+    /// `ty` with every level of reference and box removed: field access
+    /// and method calls look through any number of both.
     pub fn auto_deref(&self, mut ty: Ty) -> Ty {
+        while let Some(inner) = self.deref_target(ty) {
+            ty = inner;
+        }
+        ty
+    }
+
+    /// `ty` with every level of reference removed, but not boxes:
+    /// patterns and `.clone()` look through references only.
+    pub fn strip_refs(&self, mut ty: Ty) -> Ty {
         while let Some((inner, _)) = self.pointee(ty) {
             ty = inner;
         }
@@ -308,15 +336,21 @@ impl TyCtx {
     }
 
     /// Whether a place reached by auto-deref through `ty` may be mutated:
-    /// `None` if `ty` is not a reference, otherwise true only if every
-    /// level is `&mut`.
+    /// `None` if `ty` goes through no reference (the place's root variable
+    /// decides, also through boxes), otherwise true only if every
+    /// reference on the way is `&mut`.
     pub fn deref_mutability(&self, mut ty: Ty) -> Option<bool> {
         let mut result = None;
-        while let Some((inner, mutable)) = self.pointee(ty) {
-            result = Some(result.unwrap_or(true) && mutable);
-            ty = inner;
+        loop {
+            if let Some((inner, mutable)) = self.pointee(ty) {
+                result = Some(result.unwrap_or(true) && mutable);
+                ty = inner;
+            } else if let Some(inner) = self.box_inner(ty) {
+                ty = inner;
+            } else {
+                return result;
+            }
         }
-        result
     }
 
     /// True if a value of type `ty` holds a reference anywhere.
@@ -324,6 +358,36 @@ impl TyCtx {
         match self.kind(ty) {
             TyKind::Ref(..) => true,
             TyKind::Tuple(elems) => elems.iter().any(|t| self.contains_ref(*t)),
+            TyKind::Box(inner) => self.contains_ref(*inner),
+            _ => false,
+        }
+    }
+
+    /// True if dropping a value of type `ty` must free memory: a box, or
+    /// a tuple, struct or enum that holds one anywhere.
+    pub fn needs_drop(&self, ty: Ty) -> bool {
+        self.needs_drop_inner(ty, &mut vec![])
+    }
+
+    fn needs_drop_inner(&self, ty: Ty, visiting: &mut Vec<AdtId>) -> bool {
+        match self.kind(ty) {
+            TyKind::Box(_) => true,
+            TyKind::Tuple(elems) => elems.iter().any(|t| self.needs_drop_inner(*t, visiting)),
+            TyKind::Adt(id) => {
+                // A type that contains itself does so through a box, which
+                // answers the question on its own.
+                if visiting.contains(id) {
+                    return false;
+                }
+                visiting.push(*id);
+                let result = self
+                    .adt(*id)
+                    .all_field_tys()
+                    .into_iter()
+                    .any(|t| self.needs_drop_inner(t, visiting));
+                visiting.pop();
+                result
+            }
             _ => false,
         }
     }
@@ -340,7 +404,8 @@ impl TyCtx {
     }
 
     /// True for types whose values are copied rather than moved: scalars,
-    /// `()`, references, and tuples made only of such types.
+    /// `()`, references, and tuples made only of such types. Structs,
+    /// enums and boxes are moved.
     pub fn is_copy(&self, ty: Ty) -> bool {
         match self.kind(ty) {
             TyKind::Int(_)
@@ -352,7 +417,7 @@ impl TyCtx {
             | TyKind::Error
             | TyKind::Ref(..) => true,
             TyKind::Tuple(elems) => elems.iter().all(|t| self.is_copy(*t)),
-            TyKind::Adt(_) => false,
+            TyKind::Adt(_) | TyKind::Box(_) => false,
         }
     }
 
@@ -391,6 +456,7 @@ impl TyCtx {
             TyKind::Adt(id) => self.adt(*id).name.clone(),
             TyKind::Ref(false, inner) => format!("&{}", self.display(*inner)),
             TyKind::Ref(true, inner) => format!("&mut {}", self.display(*inner)),
+            TyKind::Box(inner) => format!("Box[{}]", self.display(*inner)),
             TyKind::Never => "!".into(),
             TyKind::Error => "{error}".into(),
         }
@@ -429,6 +495,23 @@ mod tests {
         assert_eq!(tcx.tuple_elems(a), Some(&[Ty::I64, Ty::BOOL][..]));
     }
 
+    #[test]
+    fn boxes() {
+        let mut tcx = TyCtx::new();
+        let b = tcx.intern(TyKind::Box(Ty::I64));
+        let r = tcx.intern(TyKind::Ref(true, b));
+        let bb = tcx.intern(TyKind::Box(b));
+        let t = tcx.intern(TyKind::Tuple(vec![Ty::BOOL, b]));
+        assert_eq!(tcx.display(bb), "Box[Box[i64]]");
+        assert_eq!(tcx.auto_deref(r), Ty::I64);
+        assert_eq!(tcx.strip_refs(r), b);
+        assert_eq!(tcx.deref_mutability(r), Some(true));
+        assert_eq!(tcx.deref_mutability(bb), None);
+        assert!(!tcx.is_copy(b) && !tcx.is_copy(t));
+        assert!(tcx.needs_drop(t) && tcx.needs_drop(bb) && !tcx.needs_drop(r));
+        assert!(!tcx.needs_drop(Ty::I64));
+    }
+
     #[test]
     fn integer_ranges() {
         assert_eq!(IntTy::I8.min(), -128);
```

Modify `crates/ferro_syntax/src/ast.rs`:

```diff
diff --git a/crates/ferro_syntax/src/ast.rs b/crates/ferro_syntax/src/ast.rs
index b3386a1..b651df7 100644
--- a/crates/ferro_syntax/src/ast.rs
+++ b/crates/ferro_syntax/src/ast.rs
@@ -139,6 +139,8 @@ pub enum TypeExprKind {
     Tuple(Vec<TypeExpr>),
     /// `&T` (`false`) or `&mut T` (`true`).
     Ref(bool, Box<TypeExpr>),
+    /// `Name[A, B]`: a type with type arguments, such as `Box[Node]`.
+    Generic(Ident, Vec<TypeExpr>),
 }
 
 #[derive(Debug)]
```

Modify `crates/ferro_syntax/src/dump.rs`:

```diff
diff --git a/crates/ferro_syntax/src/dump.rs b/crates/ferro_syntax/src/dump.rs
index eee4c20..7147894 100644
--- a/crates/ferro_syntax/src/dump.rs
+++ b/crates/ferro_syntax/src/dump.rs
@@ -105,6 +105,10 @@ impl Dumper<'_> {
             }
             TypeExprKind::Ref(false, inner) => format!("&{}", self.ty(inner)),
             TypeExprKind::Ref(true, inner) => format!("&mut {}", self.ty(inner)),
+            TypeExprKind::Generic(name, args) => {
+                let args: Vec<String> = args.iter().map(|t| self.ty(t)).collect();
+                format!("{}[{}]", self.name(name.sym), args.join(", "))
+            }
         }
     }
 
```

Modify `crates/ferro_syntax/src/parser.rs`:

```diff
diff --git a/crates/ferro_syntax/src/parser.rs b/crates/ferro_syntax/src/parser.rs
index e71f544..dc187ee 100644
--- a/crates/ferro_syntax/src/parser.rs
+++ b/crates/ferro_syntax/src/parser.rs
@@ -491,9 +491,16 @@ impl Parser<'_> {
             }
             TokenKind::Ident(sym) => {
                 let span = self.bump().span;
+                if !self.at(&TokenKind::LBracket) {
+                    return Some(TypeExpr {
+                        kind: TypeExprKind::Named(sym),
+                        span,
+                    });
+                }
+                let (args, end) = self.parse_type_args()?;
                 Some(TypeExpr {
-                    kind: TypeExprKind::Named(sym),
-                    span,
+                    kind: TypeExprKind::Generic(Ident { sym, span }, args),
+                    span: span.to(end),
                 })
             }
             TokenKind::LParen => {
@@ -516,6 +523,27 @@ impl Parser<'_> {
         }
     }
 
+    /// `[A, B]` after a type name. Returns the types and the span of the
+    /// closing `]`.
+    fn parse_type_args(&mut self) -> Option<(Vec<TypeExpr>, Span)> {
+        self.expect(TokenKind::LBracket)?;
+        let mut args = vec![];
+        loop {
+            self.skip_newlines();
+            if self.at(&TokenKind::RBracket) {
+                break;
+            }
+            args.push(self.parse_type()?);
+            self.skip_newlines();
+            if !self.eat(&TokenKind::Comma) {
+                break;
+            }
+        }
+        self.skip_newlines();
+        let end = self.expect(TokenKind::RBracket)?;
+        Some((args, end))
+    }
+
     // ----- blocks and statements -----------------------------------------
 
     fn parse_block(&mut self) -> Option<Block> {
@@ -1398,6 +1426,21 @@ mod tests {
         assert_eq!(body("f()\n*r = 2"), "(block (call f); => (= (* r) 2))");
     }
 
+    #[test]
+    fn generic_types() {
+        assert_eq!(
+            ok("type N struct { next: Box[N], pair: (Box[int], Box[Box[f64]]) }"),
+            "(struct N (next: Box[N]) (pair: (Box[int], Box[Box[f64]])))"
+        );
+        assert_eq!(
+            ok("fn f(a: &Box[P], b: Map[int, bool,]) -> Box[()] {}"),
+            "(fn f (a: &Box[P] b: Map[int, bool]) -> Box[()] (block))"
+        );
+        assert_eq!(ok("fn f(a: Box[]) {}"), "(fn f (a: Box[]) (block))");
+        let (_, codes) = parse_str("fn f(a: Box[int) {}");
+        assert_eq!(codes, vec!["E0101"]);
+    }
+
     #[test]
     fn enums() {
         assert_eq!(
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `boxes.fe`, `drops.fe` and `drops_panic.fe` under cc, tcc and the sanitizers (no leaks, no double frees), `box_errors.fe`, `box_moves.fe`, the borrowck tests (`drops_at_scope_end_are_unconditional`, `moved_values_are_not_dropped`, `conditional_moves_need_flags`, `reassignment_drops_the_old_value`), the parser test `generic_types`, the sema `boxes` tests in `check.rs` and `ty.rs`, the FIR pretty test `boxes_and_drops` and the validator tests `checks_boxes_and_drops` and `call_targets_have_one_predecessor`.

- [ ] **Step 5: Update the language documentation**

Add chapter 11 (boxes) and the "Drops" section of chapter 10, point the struct and enum chapters' recursive types at `Box`, note in chapter 5 that a panic drops nothing, and update the errors chapter (E0236; E0306, E0310, E0219, E0212, E0230 and E0229 for boxes) and the README.

Modify `docs/language/05-printing-panics-and-overflow.md`:

````diff
diff --git a/docs/language/05-printing-panics-and-overflow.md b/docs/language/05-printing-panics-and-overflow.md
index 1c336e2..ecd8217 100644
--- a/docs/language/05-printing-panics-and-overflow.md
+++ b/docs/language/05-printing-panics-and-overflow.md
@@ -42,7 +42,7 @@ These match what Rust prints for the same values.
 panic at main.fe:3:9: message
 ```
 
-The message goes to stderr, anything already printed to stdout is flushed first, and the process exits with status **101**. `panic` takes exactly one string literal.
+The message goes to stderr, anything already printed to stdout is flushed first, and the process exits with status **101** at once, without dropping the values that are still alive. `panic` takes exactly one string literal.
 
 ## Runtime checks
 
````

Modify `docs/language/07-structs-and-methods.md`:

````diff
diff --git a/docs/language/07-structs-and-methods.md b/docs/language/07-structs-and-methods.md
index 683ca05..ed8a0b1 100644
--- a/docs/language/07-structs-and-methods.md
+++ b/docs/language/07-structs-and-methods.md
@@ -11,7 +11,7 @@ type Point struct {
 }
 ```
 
-Write one field per line, or separate fields with commas: `type Point struct { x: int, y: int }`. A field can have any type, including tuples and other structs, and a struct may use types declared later in the file. A struct can't contain itself, directly or through other structs or tuples (E0229): its size would be infinite. Recursive data will be possible with `Box[T]`, which comes with ownership.
+Write one field per line, or separate fields with commas: `type Point struct { x: int, y: int }`. A field can have any type, including tuples and other structs, and a struct may use types declared later in the file. A struct can't contain itself, directly or through other structs or tuples (E0229): its size would be infinite. A struct can hold itself through a box, though: `next: Box[Node]` (see [Boxes](11-boxes.md#recursive-types)).
 
 A struct with no fields is written `type Empty struct {}`.
 
````

Modify `docs/language/08-enums.md`:

```diff
diff --git a/docs/language/08-enums.md b/docs/language/08-enums.md
index 96e9369..df1571b 100644
--- a/docs/language/08-enums.md
+++ b/docs/language/08-enums.md
@@ -14,7 +14,7 @@ type Shape enum {
 
 Write one variant per line, or separate them with commas: `type Color enum { Red, Green, Blue }`. Variant fields have names, and their types can be anything, including structs, tuples and other enums. An enum may use types declared later in the file.
 
-An enum can't contain itself, directly or through its fields (E0229), because its size would be infinite. Recursive types like lists and trees will be possible with `Box[T]`, which comes with ownership.
+An enum can't contain itself, directly or through its fields (E0229), because its size would be infinite. Recursive types like lists and trees hold themselves through a box: `Cons(head: int, tail: Box[List])` (see [Boxes](11-boxes.md#recursive-types)).
 
 Two variants with the same name are E0233. Two fields with the same name inside one variant are E0228.
 
```

Modify `docs/language/10-ownership.md`:

````diff
diff --git a/docs/language/10-ownership.md b/docs/language/10-ownership.md
index 8b45d0b..4e2d6c5 100644
--- a/docs/language/10-ownership.md
+++ b/docs/language/10-ownership.md
@@ -2,14 +2,14 @@
 
 Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call or `match` that made it.
 
-This chapter is being written together with the feature. Moves, `.clone()`, references and the aliasing rules work today. `Box` and drops are *planned* (Plan 3; see [below](#still-to-come-planned)).
+This chapter covers moves, `.clone()`, references, the aliasing rules, and drops, which free memory when its owner goes away. Boxes, the values that own heap memory, have [their own chapter](11-boxes.md).
 
 ## Moves
 
 Some values are *copied* when you assign or pass them, and the rest are *moved*:
 
 - **Copied:** integers, floats, `bool`, `char`, `()`, references, and tuples made only of these.
-- **Moved:** structs, enums (even ones with no data), and tuples that hold a struct or an enum.
+- **Moved:** structs, enums (even ones with no data), boxes, and tuples that hold any of these.
 
 After a value has moved, the variable it came from can't be used any more. Using it is E0301:
 
@@ -72,7 +72,7 @@ Assigning to a field of a moved variable (`v.x = 1`) is still E0301: there is no
 
 ### Only whole variables move
 
-A move takes a whole variable. You can't move a struct or enum out of a field (`p.at`, `t.0`, E0306) or out of something you only borrowed (`*r`, `r.at` with `r: &T`, `self.at` in a `&self` method, E0305). Reading Copy fields is always fine, and so is borrowing:
+A move takes a whole variable. You can't move a struct or enum out of a field (`p.at`, `t.0`, E0306), out of a box (`*b`, E0306; use `Box.into_inner(b)`), or out of something you only borrowed (`*r`, `r.at` with `r: &T`, `self.at` in a `&self` method, E0305). Reading Copy fields is always fine, and so is borrowing:
 
 ```ferro
 fn first(l: &Line) -> Point {
@@ -137,9 +137,9 @@ show(a)
 show(b)
 ```
 
-`.clone()` works on structs, enums, tuples and scalars, and looks through references: on a `r: &Point`, `r.clone()` is a `Point`. A type that defines its own `clone` method uses that one instead.
+`.clone()` works on structs, enums, tuples, boxes and scalars, and looks through references: on a `r: &Point`, `r.clone()` is a `Point`. A type that defines its own `clone` method uses that one instead.
 
-Today every value is stored inline, so a clone is a plain copy of the bytes. Once `Box` arrives (Plan 3), cloning a value that holds boxes copies what they point to, too.
+A clone is deep: cloning a value that holds boxes copies what they point to, too, so the clone and the original can change independently. Cloning a box gives a new box; see [Cloning](11-boxes.md#cloning).
 
 ## References
 
@@ -162,11 +162,11 @@ fn main() {
 
 Through a `&mut` reference you can assign (`*r = v`) and use compound assignment (`*r += 1`). Through a `&` reference you can only read.
 
-`&`, `&mut` and `*` are prefix operators, like `-` and `!`, so `*a + *b` adds the two values pointed to. Other operators don't look through references: write `*a == *b`, not `a == b` (E0219). Applying `*` to something that isn't a reference is E0219 as well.
+`&`, `&mut` and `*` are prefix operators, like `-` and `!`, so `*a + *b` adds the two values pointed to. Other operators don't look through references: write `*a == *b`, not `a == b` (E0219). Applying `*` to something that isn't a reference or a [box](11-boxes.md) is E0219 as well.
 
 ### Automatic dereferencing
 
-Field access and method calls go through references automatically, however many there are:
+Field access and method calls go through references automatically, however many there are, and through [boxes](11-boxes.md#fields-and-methods-through-boxes) too:
 
 ```ferro
 type Point struct {
@@ -325,8 +325,42 @@ t = Tree.Leaf                  // fine: the arm is over
 
 The check is conservative: the whole matched place is borrowed, not just the part a binding points to. Arms whose bindings are all copies (scalar fields) don't borrow anything, so they may change the matched place. With `&` bindings, reading the matched place, borrowing it `&` again and printing it are all fine.
 
-## Still to come (*planned*)
+## Drops
 
-The rest of Plan 3 adds:
+When the owner of a value goes away, the value is *dropped*: every box it holds is freed, along with what the box holds. There is no garbage collector and no manual freeing; the compiler inserts the drops. Only boxes own memory today; `String` and `Vec` will too (Plan 4).
+
+A value is dropped exactly once, when its owner goes away:
+
+- **Variables** are dropped at the end of the block that declares them, in reverse order of declaration. Parameters are dropped when the function returns.
+- **`break`, `continue` and `return`** drop the variables of every block they leave.
+- **Assignment** drops the old value: after `b = Box.new(2)`, the box `b` held before is freed. This also works for fields (`p.b = ...`), for `*b = ...`, and through `&mut` references.
+- **Temporaries**, the values of expressions that aren't stored anywhere, are dropped at the end of their statement: `make()` on a line of its own, `let _ = make()`, the pair in `make_pair().1`, or the box in `*Box.new(5) + 1`. Temporaries in an `if` or `while` condition, a match guard, a block's last expression, or a match arm are dropped at the end of that condition, guard, expression or arm.
+- **A value matched by `match` or `if let`** that is a temporary lives until the end of the statement; for `while let`, until the end of each iteration.
+
+A value that has moved is not dropped where it was: its new owner drops it. When a value may or may not have moved, depending on the path the program took, the compiler keeps track at run time:
+
+```ferro
+fn take(b: Box[int]) {}
+
+fn main() {
+    let a = Box.new(1)
+    if cond() {
+        take(a)       // `take` drops the box when it returns
+    }
+}                     // `a` is dropped here only if it didn't move
+```
+
+When a pattern takes a value apart, the parts that its bindings took are dropped with the bindings. The parts it matched with `_` or left out with `..` are dropped when the arm starts:
+
+```ferro
+match shape {
+    Rect(w, _) => use(w)  // the second box is dropped as the arm starts
+    Circle(r) => use(r)
+    Empty => {}
+}
+```
+
+When a match guard fails, nothing is dropped: the next arm gets the value whole.
+
+A `panic` ends the program at once, without dropping anything. The operating system reclaims the memory.
 
-- **`Box[T]`** for heap allocation and recursive types, with deterministic **drops** that free memory at the end of a scope.
````

Create `docs/language/11-boxes.md`:

````markdown
# 11. Boxes

A `Box[T]` holds a `T` on the heap. The box owns its value: when the box goes away, the value and its memory are freed with it (see [Drops](10-ownership.md#drops)). Boxes are how a type can contain itself, as lists and trees do.

## Making and using a box

`Box.new(value)` moves a value into a new box. `*b` is the value inside:

```ferro
fn main() {
    var b = Box.new(41)
    *b += 1
    println("{} {:?}", *b, b)      // 42 42
}
```

- **Reading.** `*b` reads the value if its type is Copy (scalars and tuples of them).
- **Writing.** `*b = v` and `*b += v` change the value in place. As with fields, this needs `var b`, or a box reached through a `&mut` reference.
- **Taking the value out.** `Box.into_inner(b)` moves the value out and frees the box. The box `b` moves into the call, so it can't be used afterwards (E0301).
- **Moving out with `*`.** Moving a struct, enum or box out of a box with `*b` is E0306. Use `Box.into_inner(b)`, or copy it with `(*b).clone()`.
- **Printing.** `{}` and `{:?}` print the value inside the box, as in Rust.

The type in a `let` annotation flows into `Box.new`: `let b: Box[u8] = Box.new(200)` boxes a `u8`.

A box moves like a struct; it is never copied implicitly.

## Fields and methods through boxes

Field access and method calls look through boxes, and through references, as many levels as there are:

```ferro
type Point struct {
    x: int
    y: int
}

impl Point {
    fn shift(&mut self, d: int) {
        self.x += d
        self.y += d
    }
}

fn main() {
    var p = Box.new(Point { x: 3, y: 4 })
    p.x = 10           // the same as (*p).x = 10
    p.shift(1)
    println("{:?}", p) // Point { x: 11, y: 5 }
}
```

A method that takes `self` by value can't be called on a box: that would move the value out of it (E0306). Write `Box.into_inner(b).method()`.

To pass the value in a box to a function that takes `&T`, write `&*b`, or `&**r` for `r: &Box[T]`. Automatic conversion from `&Box[T]` to `&T` is *planned*.

## Recursive types

A struct or enum can't contain itself directly (E0229), but it can contain a box of itself:

```ferro
type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

fn sum(l: &List) -> int {
    match l {
        Cons(head, tail) => head + sum(&**tail)
        Nil => 0
    }
}

fn main() {
    let l = List.Cons(1, Box.new(List.Cons(2, Box.new(List.Nil))))
    println("{} {:?}", sum(&l), l)    // 3 Cons(1, Cons(2, Nil))
}
```

Methods often read better on recursive types, because they look through the boxes on their own:

```ferro
type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

impl Tree {
    fn sum(&self) -> int {
        match self {
            Leaf => 0
            Node(l, v, r) => l.sum() + v + r.sum()
        }
    }
}
```

## Patterns and boxes

Patterns don't look into boxes. A box is matched as a whole, by `_` or by a variable. To match what is inside, match on `*b`, or on `&*b` to bind references:

```ferro
fn describe(b: Box[Shape]) {
    match &*b {
        Circle(r) => println("circle {}", r)
        _ => println("something else")
    }
}
```

A pattern on `*b` that would move a struct or enum out of the box is E0306, like `*b` itself.

## Cloning

`.clone()` on a box makes a new box with a copy of the value inside, and the clone of a struct, enum or tuple clones the boxes it holds. The copy and the original are independent:

```ferro
let a = Box.new(Box.new(7))
var c = a.clone()
**c = 8
println("{} {}", a, c)         // 7 8
```

`.clone()` on a box clones the box. To clone just the value inside, write `(*b).clone()`.

## Type arguments

`Box` is the only type that takes a type argument today. `Box` without one, `Box[A, B]`, or type arguments on any other type, such as `Point[int]`, is E0236. A box can't hold a reference (E0310), because references can't be stored. Generic types of your own are *planned* for v0.2.
````

Modify `docs/language/13-errors.md`:

```diff
diff --git a/docs/language/13-errors.md b/docs/language/13-errors.md
index 307b77f..96aa155 100644
--- a/docs/language/13-errors.md
+++ b/docs/language/13-errors.md
@@ -47,27 +47,28 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 | E0209 | `break` or `continue` outside a loop |
 | E0210 | `break` with a value inside `while` (only `loop` can produce a value) |
 | E0211 | No `fn main()`, or `main` has parameters or a return type |
-| E0212 | Two functions, or two types, with the same name, or a type named after a built-in type (`type int struct`) |
+| E0212 | Two functions, or two types, with the same name, or a type named after a built-in type (`type int struct`, `type Box struct`) |
 | E0213 | The left side of `=` is not a variable or a field of one |
 | E0214 | Calling something that isn't a function |
 | E0215 | `print`/`println`/`eprintln`/`panic` whose first argument isn't a string literal |
 | E0216 | A malformed format string (an unclosed `{`, or a stray `}`) |
 | E0217 | The number of placeholders doesn't match the number of arguments, or `panic` got more than one argument |
 | E0218 | Printing a type with `{}` that only supports `{:?}`, such as `()` |
-| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true`, `-x` with `x: u8`, or `*x` where `x` isn't a reference |
+| E0219 | An operator applied to a type that doesn't support it, e.g. `true + true`, `-x` with `x: u8`, or `*x` where `x` isn't a reference or a box |
 | E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
 | E0223 | A struct literal or struct pattern that gives the same field twice |
 | E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
 | E0225 | Calling a method or associated function that doesn't exist |
 | E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
 | E0228 | A struct, or an enum variant, that declares the same field twice |
-| E0229 | A struct or enum that contains itself, so its size would be infinite |
-| E0230 | An `impl` block for a built-in type such as `int` |
+| E0229 | A struct or enum that contains itself directly, so its size would be infinite. Hold the inner value in a box: `next: Box[Node]` |
+| E0230 | An `impl` block for a built-in type such as `int` or `Box` |
 | E0231 | A `self` parameter in a function outside an `impl` block |
 | E0232 | A method called on the type (`Counter.get()`), or an associated function called on a value (`c.new()`) |
 | E0233 | An enum that declares the same variant twice |
 | E0234 | A variant that doesn't exist, e.g. `Shape.Triangle`, in an expression or a pattern |
 | E0235 | A variant used in the wrong form: `Shape.Circle` without its fields, `Shape.Empty()` with parentheses, or a struct literal for an enum |
+| E0236 | Wrong type arguments: `Box` without one (`Box`), with more than one (`Box[int, int]`), or type arguments on a type that takes none (`Point[int]`) |
 | E0299 | A feature that isn't supported yet (e.g. string values) |
 
 ## Ownership (E03xx)
@@ -79,9 +80,9 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 | E0303 | Arguments of one call that borrow overlapping places in conflicting ways: a place borrowed `&mut` and also borrowed, read, moved or assigned by another argument (`swap(&mut a, &mut a)`, `grow(&mut p, p.x)`, `a.absorb(&mut a)`, the same `&mut` parameter passed twice), or a place borrowed `&` and also borrowed `&mut`, moved or assigned (`show(&p, p)`, `println("{} {}", n, { n = 2; 1 })`). Different fields don't overlap |
 | E0304 | Changing a place while the bindings of a `match`, `if let` or `while let` arm borrow from it: moving it, assigning to it, borrowing it `&mut` (also through a `&mut self` method or by passing the matched `&mut` reference on), or, when the bindings are `&mut`, borrowing or printing it. Change it through the bindings, or after the arm |
 | E0305 | Moving a struct or enum out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference, or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value |
-| E0306 | Moving a struct or enum out of a field of a value (`p.name`, `t.0`, `f().0`), including a `match`, `if let`, `while let` or `let` pattern on a field that binds a struct or enum by value. Copy the field with `.clone()`, take the whole value apart with a pattern, or match on `&p.name` |
+| E0306 | Moving a struct, enum or box out of a field of a value (`p.name`, `t.0`, `f().0`) or out of a box (`*b`, or calling a by-value `self` method on a box), including a `match`, `if let`, `while let` or `let` pattern on a field or on `*b` that binds a struct or enum by value. Copy the field with `.clone()`, take the whole value apart with a pattern, match on `&p.name`, or take a box's value out with `Box.into_inner(b)` |
 | E0307 | A `match` guard that moves a variable bound by its own arm, e.g. `Some(p) if consume(p)`. Borrow it in the guard instead |
-| E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |
+| E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`, `Box[&T]`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |
 
 E0301 is reported by the borrow checker, which runs after type checking: it only appears once a program has no other errors.
 
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index fcbab66..db78a97 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -38,8 +38,8 @@ $ ferro run fib.fe
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
 9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
-10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references, aliasing rules
-11. Boxes (*planned*): `Box[T]`, recursive types, drops
+10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references, aliasing rules, drops
+11. [Boxes](11-boxes.md): `Box[T]`, `*b`, `Box.into_inner`, recursive types, deep `.clone()`
 12. [The `ferro` tool](12-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 13. [Error reference](13-errors.md): every compiler error code and what it means
 
@@ -61,7 +61,7 @@ $ ferro run fib.fe
 | References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references | Implemented |
 | Moves, use-after-move checks, `.clone()` | Implemented |
 | Aliasing checks | Implemented |
-| `Box`, drops | Planned (Plan 3) |
+| `Box[T]`, recursive types, deterministic drops | Implemented |
 | `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: Box[T] and deterministic drops (drop glue, scope-exit drops, drop elaboration with flags, deep clone)"
```

---

### Task 5: Reference conversions at calls, `std.mem.swap`/`replace`, and a binary tree program

Finishes Plan 3 with the conveniences that make box-based data structures pleasant.

- **Conversions at call arguments** (functions, methods, associated functions, and `std.mem.swap`'s second argument): `&mut T` → `&T`, and through any number of boxes `&Box[T]` → `&T` and `&mut Box[T]` → `&mut T` or `&T`. Sema records a `Coercion { boxes, to }` per argument in `Tables::coercions`; lowering passes a reborrow of the place the argument points to (`r` → `&*r`, `l: &Box[T]` → `&**l`, `&b` → `&*b`). `&T` → `&mut T` stays E0202, now with a hint. Elsewhere (scrutinees, `let`) write `&*b`.
- **Aliasing sees the converted kind:** a reference *place* passed as another reference type lends with the parameter's mutability and its path goes through the boxes, so `two(m, m)` with `m: &mut T` and two `&T` parameters is fine, while `mix(m, m)` (`&mut T`, `&T`) is E0303. An explicit `&mut x` stays a mutable borrow even when the parameter is `&T`, as in Rust.
- **`std.mem.swap(&mut a, &mut b)`** and **`std.mem.replace(&mut a, v) -> T`**: `std.m.f(...)` is recognized only when `std` isn't a local. `T` comes from the first argument, which must be `&mut T` (E0202 otherwise, E0302 for an immutable place); the second argument is checked against `&mut T` (swap) or `T` (replace, with the expected type flowing in). Wrong argument counts are E0203, an unknown `std.mem.f` E0225 (`take` gets a "planned" hint), and `std.io...` or a bare `std` E0201. E0303 checks them like associated-function calls.
- **FIR:** they are ordinary `Call` terminators with `Callee::MemSwap`/`Callee::MemReplace`, so move tracking and drop elaboration need no changes: `v` is moved in and the destination initialized. Codegen inlines them: swap exchanges bitwise, replace reads the old value into the destination and stores `v`; nothing is dropped.
- **Hints:** E0306 now suggests `std.mem.replace(&mut <place>, new_value)` next to `.clone()` and `Box.into_inner`, and E0305 behind a `&mut` suggests `std.mem.replace(r, new_value)`.
- **Cascades:** a method call that didn't resolve no longer reports E0310 for its `&` arguments, so `std.mem.take(&mut p)` reports only E0225.

**Files:**
- Modify: `crates/ferro_codegen_c/src/lib.rs`
- Modify: `crates/ferro_fir/src/fir.rs`
- Modify: `crates/ferro_fir/src/lower.rs`
- Modify: `crates/ferro_fir/src/pretty.rs`
- Modify: `crates/ferro_fir/src/validate.rs`
- Modify: `crates/ferro_sema/src/check.rs`
- Modify: `crates/ferro_sema/src/expr.rs`
- Modify: `crates/ferro_sema/src/lib.rs`
- Modify: `crates/ferro_sema/src/own.rs`
- Modify: `crates/ferro_sema/src/own/alias.rs`
- Modify: `crates/ferro_sema/src/tables.rs`
- Modify: `docs/language/02-values-and-variables.md`
- Modify: `docs/language/10-ownership.md`
- Modify: `docs/language/11-boxes.md`
- Modify: `docs/language/13-errors.md`
- Modify: `docs/language/README.md`
- Test: `tests/fail/coercion_errors.fe`
- Test: `tests/fail/mem_errors.fe`
- Test: `tests/fail/mem_moves.fe`
- Test: `tests/run/bintree.fe`
- Test: `tests/run/coercions.fe`
- Test: `tests/run/mem_swap_replace.fe`

**Interfaces:**
- Consumes: Task 4's boxes (`box_inner`, `deref_target`) and drops; Task 3's `Uses::value`; Task 2's move tracking.
- Produces:
  - Sema: `pub struct Coercion { boxes: u32, to: Ty }` (exported from `ferro_sema`), `Tables.coercions: HashMap<ExprId, Coercion>`, `MethodRes::{MemSwap, MemReplace}`; `Checker::{expect_arg(ExprId, Ty) -> Ty, ref_coercion(found: Ty, expected: Ty, ignore_mutability: bool) -> Option<u32>, std_module(ExprId) -> Option<Ident>, std_call(e, recv, module: Ident, name: Ident, &[ExprId], Option<Ty>) -> Ty, mem_call(ExprId, Ident, &[ExprId], Option<Ty>) -> Ty}`; `check_call_args` uses `expect_arg`.
  - FIR: `Callee::{MemSwap, MemReplace}`; lowering `FnLowerer::{reborrow(ExprId, Coercion) -> Operand, emit_call(&Place, Callee, Vec<Operand>, Span)}` (`call_fn` now goes through `emit_call`). The validator checks `std.mem` calls (argument count, `&mut T` first argument, second argument and destination types).
  - Error codes: none new; E0201, E0202, E0225, E0303, E0305 and E0306 gain `std.mem` cases or hints.

- [ ] **Step 1: Write the failing tests**

Add the programs below. `bintree.fe` is the plan's end-to-end program: a binary search tree of `Box[Tree]` with insertion by value, through `&mut` with `std.mem.replace`, and through `&mut` bindings with conversions, plus `sum`, `depth`, `contains`, an in-order walk, a deep clone and `{:?}`. The design's separate drop-flag torture test is not needed: Task 4's `drops.fe` covers flags, and `mem_swap_replace.fe` adds conditional and in-loop `replace`.

Create `tests/fail/coercion_errors.fe`:

```ferro
// Reference arguments that can't be converted to the parameter type
// (E0202), and conversions that still conflict (E0303, E0304).
type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int)
}

fn read(n: &int) -> int { *n }
fn bump(n: &mut int) { *n += 1 }
fn look(t: &Tree) -> int { 0 }
fn both(a: &mut int, b: &int) {}
fn pair(a: &int, b: &int) {}

fn shared(r: &int, b: &Box[int], t: &Tree) {
    bump(r) // error: E0202 @ 15
    bump(b) // error: E0202 @ 16
    let n: u8 = 1
    let _ = read(&n) // error: E0202 @ 18
}

fn by_value(b: Box[int], n: int) {
    read(b) // error: E0202 @ 22
    let k = read(n) // error: E0202 @ 23
}

fn no_boxing(t: &Tree, bt: &Box[Tree]) {
    let _ = look(bt)
    no_boxing(t, t) // error: E0202 @ 28
}

fn conflicts(r: &mut int, t: &mut Tree) {
    both(r, r) // error: E0303 @ 32
    var x = 1
    pair(&mut x, &x) // error: E0303 @ 34
    pair(r, r)
    match t {
        Node(l, _) => {
            let _ = look(t) // error: E0304 @ 38
            let _ = look(l)
        }
        Leaf => {}
    }
}

fn main() {}
```

Create `tests/fail/mem_errors.fe`:

```ferro
// Misusing `std.mem.swap` and `std.mem.replace`: arguments that aren't
// `&mut` (E0202, E0302), overlapping arguments (E0303), a moved value
// (E0301 needs a program without other errors, see `mem_moves.fe`), and
// names in `std` that don't exist (E0201, E0225).
type Point struct { x: int, y: int }

fn main() {
    var a = 1
    var b = 2
    let c = 3
    var p = Point { x: 1, y: 2 }
    std.mem.swap(&a, &mut b) // error: E0202 @ 12
    std.mem.swap(&mut a, &b) // error: E0202 @ 13
    std.mem.swap(a, b) // error: E0202 @ 14
    std.mem.swap(&mut a, &mut c) // error: E0302 @ 15
    std.mem.replace(&mut a, true) // error: E0202 @ 16
    std.mem.swap(&mut a) // error: E0203 @ 17
    std.mem.swap(&mut a, &mut a) // error: E0303 @ 18
    std.mem.swap(&mut p.x, &mut p.x) // error: E0303 @ 19
    let q = std.mem.replace(&mut p, p) // error: E0303 @ 20
    std.mem.take(&mut p) // error: E0225 @ 21
    std.mem.forget(p) // error: E0225 @ 22
    std.io.read(1) // error: E0201 @ 23
    let s = std // error: E0201 @ 24
    let f = std.mem.swap // error: E0201 @ 25
    std() // error: E0201 @ 26
}
```

Create `tests/fail/mem_moves.fe`:

```ferro
// E0301 with `std.mem`: the place must hold a value, and the new value
// is moved in.
type Point struct { x: int, y: int }

fn main() {
    var p = Point { x: 1, y: 2 }
    let q = p
    let old = std.mem.replace(&mut p, Point { x: 3, y: 4 }) // error: E0301 @ 8
    var r = Point { x: 5, y: 6 }
    let s = Point { x: 7, y: 8 }
    let t = std.mem.replace(&mut r, s)
    println("{:?} {:?} {:?}", q, t, s) // error: E0301 @ 12
}
```

Create `tests/run/bintree.fe`:

```ferro
// A binary search tree of `int`s: an enum that holds itself through
// boxes. Insertion by value (consuming the tree) and in place (through
// `&mut`, with `std.mem.replace`); queries through `&Tree`, recursing
// into the boxes by passing `&Box[Tree]` bindings where `&Tree` is
// expected; an in-order walk; and a deep `.clone()`.
type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

// Takes the tree and returns a new one with `v` in it.
fn insert(t: Tree, v: int) -> Tree {
    match t {
        Leaf => Node(Box.new(Leaf), v, Box.new(Leaf))
        Node(l, x, r) => {
            if v < x {
                Node(Box.new(insert(Box.into_inner(l), v)), x, r)
            } else if v > x {
                Node(l, x, Box.new(insert(Box.into_inner(r), v)))
            } else {
                Node(l, x, r)
            }
        }
    }
}

// Inserts `v` in place: the tree behind `t` is moved out with
// `std.mem.replace`, rebuilt by `insert`, and put back.
fn insert_at(t: &mut Tree, v: int) {
    let old = std.mem.replace(t, Leaf)
    *t = insert(old, v)
}

// Inserts `v` in place without rebuilding: walks down through the `&mut`
// bindings to the leaf where `v` belongs and replaces it.
fn insert_in_place(t: &mut Tree, v: int) {
    match t {
        Node(l, x, r) => {
            if v < x {
                insert_in_place(l, v)
            } else if v > x {
                insert_in_place(r, v)
            }
            return
        }
        Leaf => {}
    }
    *t = Node(Box.new(Leaf), v, Box.new(Leaf))
}

fn sum(t: &Tree) -> int {
    match t {
        Leaf => 0
        Node(l, v, r) => sum(l) + v + sum(r)
    }
}

fn depth(t: &Tree) -> int {
    match t {
        Leaf => 0
        Node(l, _, r) => {
            let a = depth(l)
            let b = depth(r)
            if a > b { a + 1 } else { b + 1 }
        }
    }
}

fn size(t: &Tree) -> int {
    match t {
        Leaf => 0
        Node(l, _, r) => size(l) + 1 + size(r)
    }
}

fn contains(t: &Tree, v: int) -> bool {
    match t {
        Leaf => false
        Node(l, x, r) => {
            if v < x {
                contains(l, v)
            } else if v > x {
                contains(r, v)
            } else {
                true
            }
        }
    }
}

// Prints the values in order, smallest first.
fn walk(t: &Tree) {
    match t {
        Leaf => {}
        Node(l, v, r) => {
            walk(l)
            print("{} ", v)
            walk(r)
        }
    }
}

// Adds `d` to every value, through `&mut`; the order is kept. The node
// is moved out with `std.mem.replace`, taken apart, and rebuilt.
fn shift(t: &mut Tree, d: int) {
    if let Node(l, v, r) = std.mem.replace(t, Leaf) {
        var left = l
        var right = r
        shift(&mut left, d)
        shift(&mut right, d)
        *t = Node(left, v + d, right)
    }
}

fn report(name: char, t: &Tree) {
    print("{}: ", name)
    walk(t)
    println("| sum {} size {} depth {}", sum(t), size(t), depth(t))
}

fn main() {
    var t = Tree.Leaf
    var i = 0
    while i < 10 {
        // 0, 7, 4, 1, 8, 5, 2, 9, 6, 3
        t = insert(t, (i * 7) % 10)
        i += 1
    }
    t = insert(t, 4)
    report('t', &t)
    println("{} {} {}", contains(&t, 5), contains(&t, 10), contains(&t, -1))

    insert_at(&mut t, 15)
    insert_in_place(&mut t, -3)
    insert_in_place(&mut t, 12)
    report('t', &t)

    // A clone is deep: changing it leaves the original as it was.
    var c = t.clone()
    shift(&mut c, 100)
    insert_in_place(&mut c, 0)
    report('c', &c)
    report('t', &t)

    // Small trees print with `{:?}`, boxes showing as their contents.
    var small = Tree.Leaf
    insert_at(&mut small, 2)
    insert_at(&mut small, 1)
    insert_in_place(&mut small, 3)
    println("{:?}", small)
    let empty = Tree.Leaf
    println("{:?} {} {}", empty, sum(&empty), depth(&empty))
}

// expect:
// t: 0 1 2 3 4 5 6 7 8 9 | sum 45 size 10 depth 6
// true false false
// t: -3 0 1 2 3 4 5 6 7 8 9 12 15 | sum 69 size 13 depth 6
// c: 0 97 100 101 102 103 104 105 106 107 108 109 112 115 | sum 1369 size 14 depth 6
// t: -3 0 1 2 3 4 5 6 7 8 9 12 15 | sum 69 size 13 depth 6
// Node(Node(Leaf, 1, Leaf), 2, Node(Leaf, 3, Leaf))
// Leaf 0 0
```

Create `tests/run/coercions.fe`:

```ferro
// Reference arguments converted to the parameter's reference type:
// `&mut T` to `&T`, `&Box[T]` to `&T`, `&mut Box[T]` to `&mut T` or `&T`,
// through any number of boxes, for functions, methods and associated
// functions.
type Point struct {
    x: int
    y: int
}

impl Point {
    fn origin() -> Point {
        Point { x: 0, y: 0 }
    }

    fn dist(&self, other: &Point) -> int {
        let dx = if self.x > other.x { self.x - other.x } else { other.x - self.x }
        let dy = if self.y > other.y { self.y - other.y } else { other.y - self.y }
        dx + dy
    }

    fn add_from(&mut self, other: &Point) {
        self.x += other.x
        self.y += other.y
    }

    fn sum_of(a: &Point, b: &Point) -> int {
        a.x + a.y + b.x + b.y
    }
}

type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

type Cells enum {
    Cell(v: Box[int], next: Box[Cells])
    End
}

fn show(p: &Point) {
    println("({}, {})", p.x, p.y)
}

fn read(n: &int) -> int {
    *n
}

fn both(a: &Point, b: &Point) -> int {
    a.x + b.y
}

fn bump(n: &mut int) {
    *n += 1
}

fn shift(p: &mut Point, d: int) {
    p.x += d
    p.y += d
}

// `p` is `&mut Point`; `show` takes `&Point`.
fn show_twice(p: &mut Point) {
    shift(p, 1)
    show(p)
    println("{}", both(p, p))
    println("{}", Point.sum_of(p, p))
}

// `l: &Box[List]` is passed where `&List` is expected.
fn sum(l: &List) -> int {
    match l {
        Cons(head, tail) => head + sum(tail)
        Nil => 0
    }
}

// `v: &mut Box[int]` is passed where `&mut int` is expected, and `next:
// &mut Box[Cells]` where `&mut Cells` is.
fn bump_all(c: &mut Cells) {
    match c {
        Cell(v, next) => {
            bump(v)
            bump_all(next)
        }
        End => {}
    }
}

fn len(l: &List) -> int {
    match l {
        Cons(_, tail) => 1 + len(tail)
        Nil => 0
    }
}

// Shared from mutable: `tail` is `&mut Box[List]`, `len` takes `&List`.
fn len_and_grow(l: &mut List) -> int {
    match l {
        Cons(_, tail) => {
            grow(tail)
            1 + len(tail)
        }
        Nil => 0
    }
}

fn grow(l: &mut List) {
    match l {
        Cons(_, tail) => grow(tail)
        Nil => *l = Cons(0, Box.new(List.Nil))
    }
}

fn first(l: &List) -> int {
    match l {
        Cons(head, _) => head
        Nil => -1
    }
}

fn make() -> Box[int] {
    Box.new(9)
}

fn main() {
    // `&mut T` to `&T`.
    var p = Point { x: 1, y: 2 }
    show(&mut p)
    show_twice(&mut p)
    var n = 41
    println("{}", read(&mut n))

    // `&Box[T]` to `&T`, and `&mut Box[T]` to `&mut T` and `&T`.
    var b = Box.new(5)
    println("{}", read(&b))
    bump(&mut b)
    println("{} {}", read(&mut b), b)
    var bb = Box.new(Box.new(Point { x: 3, y: 4 }))
    show(&bb)
    shift(&mut bb, 10)
    show(&mut bb)

    // Methods and associated functions.
    let q = Box.new(Point { x: 10, y: 10 })
    println("{}", p.dist(&q))
    p.add_from(&q)
    show(&p)
    println("{}", Point.sum_of(&q, &bb))
    var o = Box.new(Point.origin())
    o.add_from(&mut bb)
    show(&o)

    // A temporary box is borrowed for the call, then dropped.
    println("{} {}", read(&Box.new(7)), read(&make()))

    // Recursion through boxes.
    var l = List.Cons(1, Box.new(List.Cons(2, Box.new(List.Cons(3, Box.new(List.Nil))))))
    println("{} {}", sum(&l), len(&l))
    println("{} {:?}", len_and_grow(&mut l), l)
    var cells = Cells.Cell(Box.new(1), Box.new(Cells.Cell(Box.new(2), Box.new(Cells.End))))
    bump_all(&mut cells)
    println("{:?}", cells)

    // Arguments are evaluated left to right; the converted borrow of a
    // nested call ends with that call.
    var c = Box.new(1)
    let r = read(&c) + {
        *c += 1
        read(&c)
    }
    println("{} {}", r, c)

    // Matching on a box's contents, then passing the binding on.
    let lb = Box.new(List.Cons(4, Box.new(List.Nil)))
    match &*lb {
        Cons(_, tail) => println("{} {}", first(tail), first(&lb))
        Nil => {}
    }
}

// expect:
// (1, 2)
// (2, 3)
// 5
// 10
// 41
// 5
// 6 6
// (3, 4)
// (13, 14)
// 15
// (12, 13)
// 47
// (13, 14)
// 7 9
// 6 3
// 4 Cons(1, Cons(2, Cons(3, Cons(0, Nil))))
// Cell(2, Cell(3, End))
// 3 2
// -1 4
```

Create `tests/run/mem_swap_replace.fe`:

```ferro
// `std.mem.swap` and `std.mem.replace`: exchanging values, and moving a
// value out of a field, a box or a `&mut` reference by putting another
// one in its place.
type Point struct {
    x: int
    y: int
}

type Named struct {
    id: int
    at: Box[Point]
}

type Pair struct {
    a: Box[int]
    b: Box[int]
}

type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

fn leaf() -> Box[Tree] {
    Box.new(Leaf)
}

fn node(l: Box[Tree], v: int, r: Box[Tree]) -> Box[Tree] {
    Box.new(Node(l, v, r))
}

fn take(p: Point) -> int {
    p.x * 10 + p.y
}

// Puts `v` in front through a `&mut`: the old list is moved out, and a
// new one is put back.
fn push_front(l: &mut List, v: int) {
    let old = std.mem.replace(l, Nil)
    *l = Cons(v, Box.new(old))
}

// Takes the first element off, leaving the rest in place.
fn pop_front(l: &mut List) -> int {
    match std.mem.replace(l, Nil) {
        Cons(head, tail) => {
            *l = Box.into_inner(tail)
            head
        }
        Nil => -1
    }
}

// Swaps the subtrees at every level, through the `&mut` bindings.
fn mirror(t: &mut Tree) {
    match t {
        Node(l, _, r) => {
            std.mem.swap(l, r)
            mirror(l)
            mirror(r)
        }
        Leaf => {}
    }
}

fn swap_ends(p: &mut Pair) {
    std.mem.swap(&mut p.a, &mut p.b)
}

fn main() {
    // Swapping Copy values, values that own boxes, and disjoint fields.
    var x = 1
    var y = 2
    std.mem.swap(&mut x, &mut y)
    println("{} {}", x, y)
    var p = Point { x: 1, y: 2 }
    std.mem.swap(&mut p.x, &mut p.y)
    println("{:?}", p)
    var b1 = Box.new(Point { x: 1, y: 1 })
    var b2 = Box.new(Point { x: 2, y: 2 })
    std.mem.swap(&mut b1, &mut b2)
    println("{:?} {:?}", b1, b2)
    var pair = Pair { a: Box.new(10), b: Box.new(20) }
    swap_ends(&mut pair)
    std.mem.swap(&mut *pair.a, &mut *pair.b)
    swap_ends(&mut pair)
    println("{:?}", pair)

    // `replace` returns the old value; the new one stays.
    var n: u8 = 7
    let old = std.mem.replace(&mut n, 200)
    println("{} {}", old, n)

    // Moving a field out of a struct, and a value out of a box.
    var named = Named { id: 1, at: Box.new(Point { x: 3, y: 4 }) }
    let at = std.mem.replace(&mut named.at, Box.new(Point { x: 0, y: 0 }))
    println("{:?} {:?}", at, named)
    var bp = Box.new(Point { x: 5, y: 6 })
    let inner = std.mem.replace(&mut *bp, Point { x: 7, y: 8 })
    println("{} {:?}", take(inner), bp)

    // The result can be ignored: the old value is dropped at once.
    std.mem.replace(&mut named.at, Box.new(Point { x: 9, y: 9 }))
    println("{:?}", named)

    // Through `&mut` parameters.
    var l = List.Nil
    var i = 0
    while i < 4 {
        push_front(&mut l, i)
        i += 1
    }
    println("{:?}", l)
    println("{} {}", pop_front(&mut l), pop_front(&mut l))
    println("{:?}", l)

    // In a loop: each iteration swaps a new box in, and drops the old.
    var cur = Box.new(0)
    var total = 0
    while total < 10 {
        let prev = std.mem.replace(&mut cur, Box.new(total + 1))
        total += *prev
    }
    println("{} {}", total, cur)

    // On one path only: `keep` is dropped at the end either way, and
    // holds whatever was swapped in.
    var keep = List.Cons(1, Box.new(List.Nil))
    if x > y {
        let taken = std.mem.replace(&mut keep, Nil)
        println("took {:?}", taken)
    }
    println("{:?}", keep)

    // Swapping subtrees through match bindings.
    var t = Tree.Node(node(leaf(), 1, leaf()), 2, node(leaf(), 3, node(leaf(), 4, leaf())))
    mirror(&mut t)
    println("{:?}", t)
}

// expect:
// 2 1
// Point { x: 2, y: 1 }
// Point { x: 2, y: 2 } Point { x: 1, y: 1 }
// Pair { a: 20, b: 10 }
// 7 200
// Point { x: 3, y: 4 } Named { id: 1, at: Point { x: 0, y: 0 } }
// 56 Point { x: 7, y: 8 }
// Named { id: 1, at: Point { x: 9, y: 9 } }
// Cons(3, Cons(2, Cons(1, Cons(0, Nil))))
// 3 2
// Cons(1, Cons(0, Nil))
// 12 8
// took Cons(1, Nil)
// Nil
// Node(Node(Node(Leaf, 4, Leaf), 3, Leaf), 2, Node(Leaf, 1, Leaf))
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test -p ferro_tests`

Expected: `bintree.fe`, `coercions.fe` and `mem_swap_replace.fe` fail to compile (E0201 `cannot find value std`, E0202 where a reference is converted); `coercion_errors.fe` reports extra E0202s on the lines whose conversions are valid, `mem_errors.fe` reports E0201s for `std`, and `mem_moves.fe` reports E0201/E0310 instead of E0301. All other tests pass.

- [ ] **Step 3: Implement**

Apply the changes below.

Modify `crates/ferro_codegen_c/src/lib.rs`:

```diff
diff --git a/crates/ferro_codegen_c/src/lib.rs b/crates/ferro_codegen_c/src/lib.rs
index 8cc75b3..3874855 100644
--- a/crates/ferro_codegen_c/src/lib.rs
+++ b/crates/ferro_codegen_c/src/lib.rs
@@ -391,6 +391,24 @@ impl FnGen<'_> {
                             self.loc(*span)
                         );
                     }
+                    // A bitwise exchange: both values stay owned, by the
+                    // other place.
+                    Callee::MemSwap => {
+                        let (a, b) = (self.operand(&args[0]), self.operand(&args[1]));
+                        let value_ty = self.m.tcx.deref_target(self.ty(&args[0]));
+                        let c_ty = c_type(self.m, value_ty.expect("checked by validate"));
+                        let _ = writeln!(
+                            self.out,
+                            "    {{ {c_ty} ferro_tmp = *{a}; *{a} = *{b}; *{b} = ferro_tmp; }}"
+                        );
+                        let _ = writeln!(self.out, "    {} = 0;", self.place(dest));
+                    }
+                    // The old value moves to `dest`, so it isn't dropped.
+                    Callee::MemReplace => {
+                        let (a, v) = (self.operand(&args[0]), self.operand(&args[1]));
+                        let _ = writeln!(self.out, "    {} = *{a};", self.place(dest));
+                        let _ = writeln!(self.out, "    *{a} = {v};");
+                    }
                 }
                 if let Some(t) = target {
                     let _ = writeln!(self.out, "    goto bb{};", t.0);
```

Modify `crates/ferro_fir/src/fir.rs`:

```diff
diff --git a/crates/ferro_fir/src/fir.rs b/crates/ferro_fir/src/fir.rs
index 01085f4..f3b6cc3 100644
--- a/crates/ferro_fir/src/fir.rs
+++ b/crates/ferro_fir/src/fir.rs
@@ -149,6 +149,13 @@ pub enum Callee {
     Panic {
         message: String,
     },
+    /// `std.mem.swap(a, b)`: exchanges the values behind the two `&mut T`
+    /// arguments. Nothing is dropped.
+    MemSwap,
+    /// `std.mem.replace(dest, v)`: the result is the value behind the
+    /// `&mut T` argument `dest`, which is then overwritten with `v`
+    /// without being dropped.
+    MemReplace,
 }
 
 #[derive(Clone, Debug)]
```

Modify `crates/ferro_fir/src/lower.rs`:

```diff
diff --git a/crates/ferro_fir/src/lower.rs b/crates/ferro_fir/src/lower.rs
index 4969ef3..83d8f38 100644
--- a/crates/ferro_fir/src/lower.rs
+++ b/crates/ferro_fir/src/lower.rs
@@ -25,7 +25,7 @@
 use std::collections::HashMap;
 
 use ferro_diag::Span;
-use ferro_sema::{Builtin, FnId, LocalId, MethodRes, Res, Tables};
+use ferro_sema::{Builtin, Coercion, FnId, LocalId, MethodRes, Res, Tables};
 use ferro_syntax::ast::{self, ExprId, ExprKind, Module, ReceiverKind};
 use ferro_syntax::{Interner, Symbol};
 
@@ -440,13 +440,17 @@ impl<'a> FnLowerer<'a> {
         self.operand(e)
     }
 
-    /// Lowers a list of operands left to right; all but the last are stable.
+    /// Lowers a list of operands left to right; all but the last are
+    /// stable. A call argument that sema converts to another reference
+    /// type is passed as a reborrow (see `reborrow`).
     fn operands(&mut self, es: &[ExprId]) -> Vec<Operand> {
         let n = es.len();
         es.iter()
             .enumerate()
             .map(|(i, &e)| {
-                if i + 1 < n {
+                if let Some(&c) = self.t.coercions.get(&e) {
+                    self.reborrow(e, c)
+                } else if i + 1 < n {
                     self.stable_operand(e)
                 } else {
                     self.operand(e)
@@ -455,6 +459,23 @@ impl<'a> FnLowerer<'a> {
             .collect()
     }
 
+    /// The reference argument `e` converted to the parameter type
+    /// `c.to`: a new borrow of the place `e` points to, looking through
+    /// `c.boxes` boxes. `r` becomes `&*r` (or `&mut *r`), `l: &Box[T]`
+    /// becomes `&**l`, and `&b` with `b: Box[T]` becomes `&*b`.
+    fn reborrow(&mut self, e: ExprId, c: Coercion) -> Operand {
+        let span = self.m.expr(e).span;
+        let place = match self.m.expr(e).kind {
+            ExprKind::Ref(_, a) => self.place_of(a),
+            _ => self.place_of(e).project(Proj::Deref),
+        };
+        let place = (0..c.boxes).fold(place, |p, _| p.project(Proj::Deref));
+        let (_, mutable) = self.t.tcx.pointee(c.to).expect("coerced to a reference");
+        let tmp = self.temp(c.to);
+        self.assign(&tmp, Rvalue::Ref(mutable, place), span);
+        Operand::Copy(tmp)
+    }
+
     /// The arguments of `print`/`println`/`eprintln`, left to right. They
     /// are only borrowed: Copy values are read as for `operands`, and other
     /// values are read where they are, without moving.
@@ -553,6 +574,15 @@ impl<'a> FnLowerer<'a> {
                     let op = self.operand(args[0]);
                     self.assign(dest, Rvalue::BoxNew(op), span);
                 }
+                MethodRes::MemSwap | MethodRes::MemReplace => {
+                    let ops = self.operands(args);
+                    let callee = if self.t.method[&e] == MethodRes::MemSwap {
+                        Callee::MemSwap
+                    } else {
+                        Callee::MemReplace
+                    };
+                    self.emit_call(dest, callee, ops, span);
+                }
                 MethodRes::BoxInner => {
                     if self.t.tcx.box_inner(self.t.ty(args[0])).is_none() {
                         // `Box.into_inner(return)`: nothing to unbox.
@@ -770,9 +800,14 @@ impl<'a> FnLowerer<'a> {
 
     /// A call to a user function whose arguments are already lowered.
     fn call_fn(&mut self, dest: &Place, id: FnId, args: Vec<Operand>, span: Span) {
+        self.emit_call(dest, Callee::Fn(id.0 as usize), args, span);
+    }
+
+    /// A call that returns, continuing in a new block.
+    fn emit_call(&mut self, dest: &Place, callee: Callee, args: Vec<Operand>, span: Span) {
         let next = self.new_block();
         self.terminate(Terminator::Call {
-            callee: Callee::Fn(id.0 as usize),
+            callee,
             args,
             dest: dest.clone(),
             target: Some(next),
@@ -812,14 +847,6 @@ impl<'a> FnLowerer<'a> {
             }
             Res::Local(_) => unreachable!("calling a local is rejected by type checking"),
         };
-        let next = self.new_block();
-        self.terminate(Terminator::Call {
-            callee,
-            args,
-            dest: dest.clone(),
-            target: Some(next),
-            span,
-        });
-        self.switch_to(next);
+        self.emit_call(dest, callee, args, span);
     }
 }
```

Modify `crates/ferro_fir/src/pretty.rs`:

```diff
diff --git a/crates/ferro_fir/src/pretty.rs b/crates/ferro_fir/src/pretty.rs
index f46bbf3..f234288 100644
--- a/crates/ferro_fir/src/pretty.rs
+++ b/crates/ferro_fir/src/pretty.rs
@@ -137,6 +137,8 @@ pub fn pretty_fn(m: &FirModule, f: &FirFn) -> String {
                         format!("{kind}[{} pieces]", pieces.len())
                     }
                     Callee::Panic { message } => format!("panic[{message:?}]"),
+                    Callee::MemSwap => "std.mem.swap".to_string(),
+                    Callee::MemReplace => "std.mem.replace".to_string(),
                 };
                 let target = target.map(|t| format!(" -> bb{}", t.0)).unwrap_or_default();
                 format!("{} = {}({}){}", place(dest), name, args.join(", "), target)
@@ -573,6 +575,59 @@ fn f(_1: Box[i64], _2: (Box[i64], Box[i64])) -> i64 {
         assert_eq!(pretty_fn(&m, &m.fns[0]), expected);
     }
 
+    #[test]
+    fn coercions_and_std_mem() {
+        let src = "fn read(n: &int) -> int { *n }
+fn f(r: &mut Box[int], b: Box[int]) -> int {
+    var c = b
+    std.mem.swap(r, &mut c)
+    let old = std.mem.replace(&mut c, Box.new(1))
+    read(r) + read(&old)
+}
+fn main() {}";
+        // A converted argument is a new borrow of the place it points to
+        // (`&**r`, `&*old`); `std.mem` functions are calls.
+        let m = lower(src);
+        let expected = "\
+fn f(_1: &mut Box[i64], _2: Box[i64]) -> i64 {
+    let _3: Box[i64] // c
+    let _4: ()
+    let _5: &mut Box[i64]
+    let _6: &mut Box[i64]
+    let _7: Box[i64] // old
+    let _8: &mut Box[i64]
+    let _9: Box[i64]
+    let _10: i64
+    let _11: &i64
+    let _12: i64
+    let _13: &i64
+  bb0:
+    _3 = move _2
+    _5 = _1
+    _6 = &mut _3
+    _4 = std.mem.swap(_5, _6) -> bb1
+  bb1:
+    _8 = &mut _3
+    _9 = box_new(1)
+    _7 = std.mem.replace(_8, move _9) -> bb2
+  bb2:
+    drop _9
+    _11 = &(*(*_1))
+    _10 = read(_11) -> bb3
+  bb3:
+    _13 = &(*_7)
+    _12 = read(_13) -> bb4
+  bb4:
+    _0 = _10 + _12
+    drop _7
+    drop _3
+    drop _2
+    return
+}
+";
+        assert_eq!(pretty_fn(&m, &m.fns[1]), expected);
+    }
+
     #[test]
     fn loop_with_break_value() {
         let got = pretty("fn f() -> int { loop { break 7 } }\nfn main() {}", 0);
```

Modify `crates/ferro_fir/src/validate.rs`:

```diff
diff --git a/crates/ferro_fir/src/validate.rs b/crates/ferro_fir/src/validate.rs
index e903098..585ce12 100644
--- a/crates/ferro_fir/src/validate.rs
+++ b/crates/ferro_fir/src/validate.rs
@@ -349,6 +349,36 @@ impl Validator<'_> {
                         }
                         Ok(())
                     }
+                    Callee::MemSwap | Callee::MemReplace => {
+                        let swap = matches!(callee, Callee::MemSwap);
+                        let name = if swap {
+                            "std.mem.swap"
+                        } else {
+                            "std.mem.replace"
+                        };
+                        let [a, b] = args.as_slice() else {
+                            return Err(format!("`{name}` takes 2 arguments"));
+                        };
+                        let a_ty = self.operand_ty(a)?;
+                        let TyKind::Ref(true, value_ty) = *self.m.tcx.kind(a_ty) else {
+                            return Err(format!(
+                                "first argument to `{name}` has type `{}`, expected a `&mut`",
+                                self.ty_name(a_ty)
+                            ));
+                        };
+                        let second = format!("second argument to `{name}`");
+                        if swap {
+                            self.expect_ty(&second, self.operand_ty(b)?, a_ty)?;
+                            self.expect_ty("call destination", dest_ty, Ty::UNIT)?;
+                        } else {
+                            self.expect_ty(&second, self.operand_ty(b)?, value_ty)?;
+                            self.expect_ty("call destination", dest_ty, value_ty)?;
+                        }
+                        if target.is_none() {
+                            return Err(format!("call to `{name}` has no return block"));
+                        }
+                        Ok(())
+                    }
                 }
             }
         }
@@ -552,6 +582,56 @@ mod tests {
         );
     }
 
+    #[test]
+    fn checks_std_mem_calls() {
+        // `_2: &mut i64`, `_3: &i64`. `_1 = std.mem.replace(_2, 5)` is
+        // fine; swapping with a `&` or replacing with a `bool` is not.
+        let mut m = module(unit_fn(vec![], Terminator::Return));
+        let mut_ref = m.tcx.intern(TyKind::Ref(true, Ty::I64));
+        let shared_ref = m.tcx.intern(TyKind::Ref(false, Ty::I64));
+        let f = &mut m.fns[0];
+        for ty in [mut_ref, shared_ref] {
+            f.locals.push(LocalDecl { ty, name: None });
+        }
+        let call = |callee: Callee, args: Vec<Operand>, dest: u32| Terminator::Call {
+            callee,
+            args,
+            dest: Place::local(Local(dest)),
+            target: Some(BlockId(1)),
+            span: Span::new(0, 0),
+        };
+        let r = |l: u32| Operand::Copy(Place::local(Local(l)));
+        let five = Operand::Const(Const::Int(5), Ty::I64);
+        let with_call = |m: &FirModule, term: Terminator| {
+            let mut m = m.clone();
+            m.fns[0].blocks = vec![
+                BasicBlock {
+                    stmts: vec![],
+                    term,
+                },
+                BasicBlock {
+                    stmts: vec![assign(0, Rvalue::Use(Operand::unit()))],
+                    term: Terminator::Return,
+                },
+            ];
+            validate(&m)
+        };
+        let ok = call(Callee::MemReplace, vec![r(2), five.clone()], 1);
+        assert_eq!(with_call(&m, ok), Ok(()));
+        let ok = call(Callee::MemSwap, vec![r(2), r(2)], 0);
+        assert_eq!(with_call(&m, ok), Ok(()));
+        let shared = call(Callee::MemSwap, vec![r(3), r(2)], 0);
+        assert_eq!(
+            with_call(&m, shared),
+            Err("invalid FIR in `main`: bb0: first argument to `std.mem.swap` has type `&i64`, expected a `&mut`".into())
+        );
+        let wrong = call(Callee::MemReplace, vec![r(2), Operand::bool(true)], 1);
+        assert_eq!(
+            with_call(&m, wrong),
+            Err("invalid FIR in `main`: bb0: second argument to `std.mem.replace` has type `bool`, expected `i64`".into())
+        );
+    }
+
     #[test]
     fn checks_references() {
         // `_2: &mut i64`; `_2 = &mut _1` then `*_2 = 5` is fine.
```

Modify `crates/ferro_sema/src/check.rs`:

```diff
diff --git a/crates/ferro_sema/src/check.rs b/crates/ferro_sema/src/check.rs
index 38fffc3..72d6606 100644
--- a/crates/ferro_sema/src/check.rs
+++ b/crates/ferro_sema/src/check.rs
@@ -1343,6 +1343,84 @@ fn main() {}");
         assert_eq!(with_p("let b = Box.into_inner(p)"), Vec::<&str>::new());
     }
 
+    #[test]
+    fn reference_coercions() {
+        // `&mut T` to `&T`, and references to boxes to references to their
+        // contents, for functions, methods and associated functions.
+        ok("type P struct { x: int }
+impl P {
+ fn new() -> P { P { x: 0 } }
+ fn add(&mut self, o: &P) { self.x += o.x }
+ fn both(a: &P, b: &mut P) -> int { a.x + b.x }
+}
+fn read(n: &int) -> int { *n }
+fn bump(n: &mut int) { *n += 1 }
+fn f(r: &mut int, b: &Box[int], mb: &mut Box[Box[int]], p: &mut Box[P]) {
+ let _ = read(r) + read(b) + read(mb)
+ bump(mb)
+ var q = P.new()
+ q.add(p)
+ let _ = P.both(p, &mut q)
+}
+fn main() {}");
+        let with = |body: &str| {
+            codes(&format!(
+                "fn read(n: &int) -> int {{ *n }}
+fn bump(n: &mut int) {{ *n += 1 }}
+fn two(a: &int, b: &int) {{}}
+fn mix(a: &mut int, b: &int) {{}}
+fn f(r: &int, m: &mut int, b: Box[int]) {{
+{body}
+}}
+fn main() {{}}"
+            ))
+        };
+        assert_eq!(with("bump(r)"), ["E0202"]);
+        assert_eq!(with("let _ = read(b)"), ["E0202"]);
+        assert_eq!(with("let _ = read(1)"), ["E0202"]);
+        // A `&mut` passed as `&` lends shared; an explicit `&mut x` stays
+        // a mutable borrow.
+        assert_eq!(with("two(m, m)"), Vec::<&str>::new());
+        assert_eq!(with("mix(m, m)"), ["E0303"]);
+        assert_eq!(with("var x = 1\ntwo(&mut x, &x)"), ["E0303"]);
+    }
+
+    #[test]
+    fn std_mem() {
+        ok("type P struct { x: int }
+fn f(r: &mut P) -> P {
+ var a = 1
+ var b = 2
+ std.mem.swap(&mut a, &mut b)
+ let n: u8 = std.mem.replace(&mut 5, 6)
+ std.mem.replace(r, P { x: n.as_int() })
+}
+fn main() {}");
+        assert_eq!(
+            body_codes("var a = 1\nlet b = 2\nstd.mem.swap(&mut a, &b)"),
+            ["E0202"]
+        );
+        assert_eq!(
+            body_codes("var a = 1\nstd.mem.swap(&mut a, &mut a)"),
+            ["E0303"]
+        );
+        assert_eq!(
+            body_codes("let a = 1\nlet _ = std.mem.replace(&mut a, 2)"),
+            ["E0302"]
+        );
+        assert_eq!(body_codes("var a = 1\nstd.mem.replace(&mut a)"), ["E0203"]);
+        assert_eq!(body_codes("var a = 1\nstd.mem.take(&mut a)"), ["E0225"]);
+        assert_eq!(body_codes("std.fs.read(1)"), ["E0201"]);
+        assert_eq!(body_codes("let s = std"), ["E0201"]);
+        // A variable called `std` is an ordinary value.
+        assert_eq!(
+            codes(
+                "type M struct { mem: int }\nfn main() { let std = M { mem: 1 }\n let _ = std.mem }"
+            ),
+            Vec::<&str>::new()
+        );
+    }
+
     #[test]
     fn impl_errors() {
         assert_eq!(codes("impl Nope {}\nfn main() {}"), ["E0204"]);
```

Modify `crates/ferro_sema/src/expr.rs`:

```diff
diff --git a/crates/ferro_sema/src/expr.rs b/crates/ferro_sema/src/expr.rs
index d7d2d64..9941801 100644
--- a/crates/ferro_sema/src/expr.rs
+++ b/crates/ferro_sema/src/expr.rs
@@ -9,7 +9,13 @@ use ferro_syntax::ast::*;
 use crate::LocalId;
 use crate::check::{Checker, LoopCx, LoopKind};
 use crate::format::parse_format;
-use crate::{Builtin, FmtPiece, MethodRes, Res, Ty, TyKind};
+use crate::{Builtin, Coercion, FmtPiece, MethodRes, Res, Ty, TyKind};
+
+/// The functions of `std`, for hints.
+const STD_FNS: &str = "call its functions by their full path: `std.mem.swap(&mut a, &mut b)`, `std.mem.replace(&mut place, value)`";
+
+/// The functions of `std.mem`, for hints.
+const STD_MEM_FNS: &str = "`swap(&mut a, &mut b)` and `replace(&mut place, value)`";
 
 /// See `Checker::place_mutability`.
 pub(crate) enum PlaceMut {
@@ -751,6 +757,7 @@ impl Checker<'_> {
                 let msg = format!("cannot find value `{}` in this scope", self.name(sym));
                 let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
                 let d = self.variant_hint(d, sym);
+                let d = self.std_hint(d, sym);
                 self.err(d);
                 Ty::ERROR
             }
@@ -785,6 +792,7 @@ impl Checker<'_> {
                 let msg = format!("cannot find function `{}` in this scope", self.name(sym));
                 let d = Diagnostic::error("E0201", msg).primary(span, "not found in this scope");
                 let d = self.variant_hint(d, sym);
+                let d = self.std_hint(d, sym);
                 self.err(d);
                 Ty::ERROR
             }
@@ -823,7 +831,7 @@ impl Checker<'_> {
         for (i, a) in args.iter().enumerate() {
             match params.get(i) {
                 Some(&p) => {
-                    self.expect(*a, p);
+                    self.expect_arg(*a, p);
                 }
                 None => {
                     self.expr(*a);
@@ -832,6 +840,57 @@ impl Checker<'_> {
         }
     }
 
+    /// Checks call argument `a` against parameter type `param`. A
+    /// reference argument may be passed as a different reference type
+    /// (see `ref_coercion`); the conversion is recorded for lowering.
+    fn expect_arg(&mut self, a: ExprId, param: Ty) -> Ty {
+        let ty = self.expr_with(a, Some(param));
+        if let Some(boxes) = self.ref_coercion(ty, param, false) {
+            self.t.coercions.insert(a, Coercion { boxes, to: param });
+            return ty;
+        }
+        if self.ref_coercion(ty, param, true).is_some() {
+            let span = self.span(a);
+            let msg = format!(
+                "expected `{}`, found `{}`",
+                self.ty_name(param),
+                self.ty_name(ty)
+            );
+            self.err(
+                Diagnostic::error("E0202", "mismatched types")
+                    .primary(span, msg)
+                    .hint("a `&` reference only allows reading, so it can't be passed as `&mut`; borrow with `&mut` instead"),
+            );
+            return ty;
+        }
+        let span = self.span(a);
+        self.coerce(ty, param, span);
+        ty
+    }
+
+    /// If a value of reference type `found` can be passed where the
+    /// reference type `expected` is wanted, the number of boxes to look
+    /// through: `&mut T` becomes `&T`, and a reference to a box becomes a
+    /// reference to its contents (`&Box[T]` to `&T`, `&mut Box[T]` to
+    /// `&mut T` or `&T`), through any number of boxes. With
+    /// `ignore_mutability`, also `&T` to `&mut T`, for the error message.
+    fn ref_coercion(&self, found: Ty, expected: Ty, ignore_mutability: bool) -> Option<u32> {
+        if found == expected {
+            return None;
+        }
+        let (mut inner, from_mut) = self.t.tcx.pointee(found)?;
+        let (target, to_mut) = self.t.tcx.pointee(expected)?;
+        if to_mut && !from_mut && !ignore_mutability {
+            return None;
+        }
+        let mut boxes = 0;
+        while inner != target {
+            inner = self.t.tcx.box_inner(inner)?;
+            boxes += 1;
+        }
+        Some(boxes)
+    }
+
     /// Adds "did you mean `E.V`?" when some enum has a variant named `sym`.
     fn variant_hint(&self, d: Diagnostic, sym: Symbol) -> Diagnostic {
         let found = self
@@ -952,6 +1011,9 @@ impl Checker<'_> {
         args: &[ExprId],
         expected: Option<Ty>,
     ) -> Ty {
+        if let Some(module) = self.std_module(recv) {
+            return self.std_call(e, recv, module, name, args, expected);
+        }
         if self.is_box_name(recv) {
             self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
             return self.box_call(e, name, args, expected);
@@ -1095,6 +1157,141 @@ impl Checker<'_> {
         }
     }
 
+    /// If `e` is `std.m` (and `std` isn't a variable), the module name
+    /// `m`. `std` isn't a value: its functions are only called by their
+    /// full path, `std.mem.swap(...)`.
+    fn std_module(&self, e: ExprId) -> Option<Ident> {
+        let ExprKind::Field(base, module) = self.m.expr(e).kind else {
+            return None;
+        };
+        let ExprKind::Name(sym) = self.m.expr(base).kind else {
+            return None;
+        };
+        let is_std = self.name(sym) == "std" && self.lookup(sym).is_none();
+        is_std.then_some(module)
+    }
+
+    /// Adds a hint about how `std` is used when an unknown name is `std`.
+    fn std_hint(&self, d: Diagnostic, sym: Symbol) -> Diagnostic {
+        if self.name(sym) == "std" {
+            d.hint(format!("`std` can't be used on its own; {STD_FNS}"))
+        } else {
+            d
+        }
+    }
+
+    /// `std.module.name(args)`. Only `std.mem` exists.
+    fn std_call(
+        &mut self,
+        e: ExprId,
+        recv: ExprId,
+        module: Ident,
+        name: Ident,
+        args: &[ExprId],
+        expected: Option<Ty>,
+    ) -> Ty {
+        self.t.expr_ty[recv.0 as usize] = Ty::UNIT;
+        if let ExprKind::Field(base, _) = self.m.expr(recv).kind {
+            self.t.expr_ty[base.0 as usize] = Ty::UNIT;
+        }
+        if self.name(module.sym) != "mem" {
+            self.check_args_only(args);
+            let msg = format!("cannot find module `std.{}`", self.name(module.sym));
+            self.err(
+                Diagnostic::error("E0201", msg)
+                    .primary(module.span, "not found in `std`")
+                    .hint(format!(
+                        "the only module of `std` so far is `std.mem`; {STD_FNS}"
+                    )),
+            );
+            return Ty::ERROR;
+        }
+        self.mem_call(e, name, args, expected)
+    }
+
+    /// `std.mem.swap(&mut a, &mut b)` or `std.mem.replace(&mut a, v)`.
+    /// The value type `T` comes from the first argument, which must be a
+    /// `&mut T`; the second is a `&mut T` for `swap` and a `T` for
+    /// `replace`, which returns a `T`.
+    fn mem_call(&mut self, e: ExprId, name: Ident, args: &[ExprId], expected: Option<Ty>) -> Ty {
+        let method = self.name(name.sym).to_string();
+        let res = match method.as_str() {
+            "swap" => MethodRes::MemSwap,
+            "replace" => MethodRes::MemReplace,
+            _ => {
+                self.check_args_only(args);
+                let msg = format!("cannot find function `std.mem.{method}`");
+                let hint = if method == "take" {
+                    "`std.mem.take` is planned: it comes with `String`, `Vec` and `Option`. Use `std.mem.replace(&mut place, new_value)` for now".to_string()
+                } else {
+                    format!("`std.mem` has {STD_MEM_FNS}")
+                };
+                self.err(
+                    Diagnostic::error("E0225", msg)
+                        .primary(name.span, "not found in `std.mem`")
+                        .hint(hint),
+                );
+                return Ty::ERROR;
+            }
+        };
+        // Recorded even if the arguments are wrong, so that `&mut` in them
+        // counts as a call argument (E0310).
+        self.t.method.insert(e, res);
+        let result = |value: Ty| {
+            if res == MethodRes::MemSwap {
+                Ty::UNIT
+            } else {
+                value
+            }
+        };
+        if args.len() != 2 {
+            self.check_args_only(args);
+            let msg = format!(
+                "function `std.mem.{method}` takes 2 argument(s) but {} were supplied",
+                args.len()
+            );
+            let span = self.span(e);
+            self.err(Diagnostic::error("E0203", msg).primary(span, ""));
+            return result(Ty::ERROR);
+        }
+        // `std.mem.replace(&mut x, 1)` where a `u8` is expected: `x` is one.
+        let hint = expected
+            .filter(|t| res == MethodRes::MemReplace && !matches!(*t, Ty::ERROR | Ty::NEVER))
+            .map(|t| self.t.tcx.intern(TyKind::Ref(true, t)));
+        let first = self.expr_with(args[0], hint);
+        let value_ty = match self.t.tcx.pointee(first) {
+            Some((t, true)) => t,
+            _ if matches!(first, Ty::ERROR | Ty::NEVER) => Ty::ERROR,
+            found => {
+                let span = self.span(args[0]);
+                let wanted = match found {
+                    Some((t, false)) => format!("&mut {}", self.ty_name(t)),
+                    _ => "&mut _".to_string(),
+                };
+                let msg = format!("expected `{wanted}`, found `{}`", self.ty_name(first));
+                self.err(
+                    Diagnostic::error("E0202", "mismatched types")
+                        .primary(span, msg)
+                        .hint(format!(
+                            "`std.mem.{method}` changes the value, so it needs a mutable borrow: `&mut x`"
+                        )),
+                );
+                Ty::ERROR
+            }
+        };
+        if value_ty == Ty::ERROR {
+            self.expr(args[1]);
+            return result(Ty::ERROR);
+        }
+        if res == MethodRes::MemSwap {
+            let param = self.t.tcx.intern(TyKind::Ref(true, value_ty));
+            self.expect_arg(args[1], param);
+        } else {
+            self.expect(args[1], value_ty);
+        }
+        result(value_ty)
+    }
+
     /// `Type.f(args)`: an associated function call.
     fn assoc_call(
         &mut self,
```

Modify `crates/ferro_sema/src/lib.rs`:

```diff
diff --git a/crates/ferro_sema/src/lib.rs b/crates/ferro_sema/src/lib.rs
index 9542e10..f455541 100644
--- a/crates/ferro_sema/src/lib.rs
+++ b/crates/ferro_sema/src/lib.rs
@@ -13,6 +13,6 @@ mod ty;
 pub use check::{check, check_with};
 pub use format::FmtPiece;
 pub use tables::{
-    Builtin, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, MethodRes, Res, Tables,
+    Builtin, Coercion, FnId, FnInfo, FnSig, FnSource, LocalId, LocalInfo, MethodRes, Res, Tables,
 };
 pub use ty::{AdtDef, AdtId, AdtKind, FieldDef, FloatTy, IntTy, Ty, TyCtx, TyKind, VariantDef};
```

Modify `crates/ferro_sema/src/own.rs`:

```diff
diff --git a/crates/ferro_sema/src/own.rs b/crates/ferro_sema/src/own.rs
index dbdf136..1e37484 100644
--- a/crates/ferro_sema/src/own.rs
+++ b/crates/ferro_sema/src/own.rs
@@ -15,6 +15,7 @@ use ferro_diag::Diagnostic;
 use ferro_syntax::ast::*;
 
 use crate::check::Checker;
+use crate::expr::PlaceMut;
 use crate::{Builtin, LocalId, MethodRes, Res, Ty};
 
 /// Where a type is written, for the E0310 checks.
@@ -149,10 +150,18 @@ impl Checker<'_> {
                 self.escapes_in_all(args, is_call)
             }
             ExprKind::MethodCall(recv, _, args) => {
-                let is_call = matches!(
-                    self.t.method.get(&e),
-                    Some(MethodRes::Method(_) | MethodRes::Assoc(_))
-                );
+                // A call that didn't resolve (`std.mem.take`) is reported
+                // already; its `&` arguments aren't reported again.
+                let is_call = !self.t.variant.contains_key(&e)
+                    && matches!(
+                        self.t.method.get(&e),
+                        None | Some(
+                            MethodRes::Method(_)
+                                | MethodRes::Assoc(_)
+                                | MethodRes::MemSwap
+                                | MethodRes::MemReplace
+                        )
+                    );
                 self.escapes_in(*recv, false) | self.escapes_in_all(args, is_call)
             }
             ExprKind::Tuple(elems) => {
@@ -333,9 +342,16 @@ impl MoveCheck<'_, '_> {
             ExprKind::Field(base, _) | ExprKind::TupleField(base, _, _) | ExprKind::Deref(base) => {
                 if self.through_ref(e) {
                     let msg = format!("cannot move out of `{text}`, which is behind a reference");
+                    let behind_mut =
+                        matches!(self.cx.place_mutability(e), PlaceMut::BehindRef(true));
+                    let hint = if behind_mut && !suggest_ref_match {
+                        replace_hint(&text)
+                    } else {
+                        borrow_hint(&text, suggest_ref_match)
+                    };
                     Diagnostic::error("E0305", msg)
                         .primary(span, format!("moves a `{ty}` out of a borrowed value"))
-                        .hint(borrow_hint(&text, suggest_ref_match))
+                        .hint(hint)
                 } else if let ExprKind::Deref(base) = self.cx.m.expr(e).kind
                     && self.rooted_in_variable(e)
                 {
@@ -347,7 +363,7 @@ impl MoveCheck<'_, '_> {
                         )
                     } else {
                         format!(
-                            "take the value out with `Box.into_inner({base_text})`, or copy it with `({text}).clone()`"
+                            "take the value out with `Box.into_inner({base_text})`, swap it out with `std.mem.replace(&mut {text}, new_value)`, or copy it with `({text}).clone()`"
                         )
                     };
                     Diagnostic::error("E0306", msg)
@@ -364,7 +380,7 @@ impl MoveCheck<'_, '_> {
                         borrow_hint(&text, true)
                     } else {
                         format!(
-                            "copy it with `{text}.clone()`, or take `{base_text}` apart with a pattern (`let` or `match`)"
+                            "swap it out with `std.mem.replace(&mut {text}, new_value)`, copy it with `{text}.clone()`, or take `{base_text}` apart with a pattern (`let` or `match`)"
                         )
                     };
                     Diagnostic::error("E0306", msg)
@@ -576,6 +592,21 @@ impl MoveCheck<'_, '_> {
     }
 }
 
+/// The hint for a move out of `text`, which is behind a `&mut`
+/// reference: swap a new value in with `std.mem.replace`, or copy it. For
+/// `*r` with `r` a variable, the reference `r` itself is passed.
+fn replace_hint(text: &str) -> String {
+    let is_name = |r: &&str| r.chars().all(|c| c.is_alphanumeric() || c == '_');
+    match text.strip_prefix('*').filter(is_name) {
+        Some(r) => format!(
+            "swap it out with `std.mem.replace({r}, new_value)`, or copy it with `{r}.clone()`"
+        ),
+        None => format!(
+            "swap it out with `std.mem.replace(&mut {text}, new_value)`, or copy it with `{text}.clone()`"
+        ),
+    }
+}
+
 /// The hint for a move out of `text` that should borrow instead. For a
 /// scrutinee, matching on a reference makes the bindings references. A
 /// dereference `*r` is suggested as `r` itself, since `.clone()` and
```

Modify `crates/ferro_sema/src/own/alias.rs`:

```diff
diff --git a/crates/ferro_sema/src/own/alias.rs b/crates/ferro_sema/src/own/alias.rs
index 6596c35..19a0839 100644
--- a/crates/ferro_sema/src/own/alias.rs
+++ b/crates/ferro_sema/src/own/alias.rs
@@ -226,15 +226,24 @@ impl<'c, 'a> Uses<'c, 'a> {
 
     /// The value of `e` is used. A place is read (or moved, if it isn't
     /// Copy); a place holding a reference lends what it points to, with
-    /// the reference's mutability.
+    /// the reference's mutability, or, for an argument passed as another
+    /// reference type, with that one's (`&mut T` passed as `&T` lends
+    /// it shared).
     fn value(&mut self, e: ExprId) {
         let ty = self.cx.t.ty(e);
         if let Some((_, mutable)) = self.cx.t.tcx.pointee(ty)
             && let Some(path) = self.cx.path_of(e)
         {
+            let (mutable, boxes) = match self.cx.t.coercions.get(&e) {
+                Some(c) => {
+                    let (_, to_mut) = self.cx.t.tcx.pointee(c.to).expect("coerced to a reference");
+                    (to_mut, c.boxes as usize)
+                }
+                None => (mutable, 0),
+            };
             let access = if mutable { Access::Mut } else { Access::Shared };
             let text = format!("*{}", self.cx.place_text(e));
-            self.push(path.deref(1), access, self.cx.span(e), text);
+            self.push(path.deref(1 + boxes), access, self.cx.span(e), text);
             return;
         }
         let access = if self.cx.t.tcx.is_copy(ty) {
@@ -437,8 +446,15 @@ impl<'c, 'a> Uses<'c, 'a> {
             },
             Some(MethodRes::Clone) => self.receiver(recv, Access::Shared, name),
             Some(MethodRes::Cast(_)) => self.value(recv),
-            // The receiver is a type name.
-            Some(MethodRes::Assoc(_) | MethodRes::BoxNew | MethodRes::BoxInner) | None => {}
+            // The receiver is a type name or `std.mem`.
+            Some(
+                MethodRes::Assoc(_)
+                | MethodRes::BoxNew
+                | MethodRes::BoxInner
+                | MethodRes::MemSwap
+                | MethodRes::MemReplace,
+            )
+            | None => {}
         }
     }
 }
@@ -620,6 +636,10 @@ impl AliasCheck<'_, '_> {
     }
 
     fn method_call(&mut self, e: ExprId, recv: ExprId, args: &[ExprId]) {
+        let ExprKind::MethodCall(_, name, _) = &self.cx.m.expr(e).kind else {
+            unreachable!("method_call is called on method calls")
+        };
+        let mut callee = self.cx.name(name.sym).to_string();
         let mut per_arg = vec![];
         match self.cx.t.method.get(&e).copied() {
             Some(MethodRes::Method(_)) => {
@@ -629,8 +649,11 @@ impl AliasCheck<'_, '_> {
                 per_arg.push(uses.out);
             }
             Some(MethodRes::Assoc(_)) => {}
+            Some(MethodRes::MemSwap | MethodRes::MemReplace) => {
+                callee = format!("std.mem.{callee}");
+            }
             // Casts and `.clone()` take no arguments, and variant
-            // constructors only move theirs.
+            // constructors and `Box` functions only move theirs.
             _ => return,
         }
         for &a in args {
@@ -638,11 +661,7 @@ impl AliasCheck<'_, '_> {
             uses.value(a);
             per_arg.push(uses.out);
         }
-        let ExprKind::MethodCall(_, name, _) = &self.cx.m.expr(e).kind else {
-            unreachable!("method_call is called on method calls")
-        };
-        let cx = self.cx;
-        self.check_call(cx.name(name.sym), per_arg);
+        self.check_call(&callee, per_arg);
     }
 
     /// Reports the first pair of conflicting accesses made by different
```

Modify `crates/ferro_sema/src/tables.rs`:

```diff
diff --git a/crates/ferro_sema/src/tables.rs b/crates/ferro_sema/src/tables.rs
index 150ef8a..26ddf47 100644
--- a/crates/ferro_sema/src/tables.rs
+++ b/crates/ferro_sema/src/tables.rs
@@ -73,6 +73,24 @@ pub enum MethodRes {
     /// `Box.into_inner(b)`: moves the contents out of box `b` and frees
     /// the box.
     BoxInner,
+    /// `std.mem.swap(a, b)`: exchanges the values behind two `&mut T`.
+    MemSwap,
+    /// `std.mem.replace(dest, v)`: stores `v` behind the `&mut T` `dest`
+    /// and returns the value that was there.
+    MemReplace,
+}
+
+/// An argument whose reference type is converted to the parameter's:
+/// `&mut T` to `&T`, and through boxes, `&Box[T]` to `&T` and
+/// `&mut Box[T]` to `&mut T` or `&T`. The argument is passed as a
+/// reborrow of the place it points to, with `boxes` more dereferences:
+/// `&*r`, `&**l` for `l: &Box[T]`.
+#[derive(Clone, Copy, Debug, PartialEq, Eq)]
+pub struct Coercion {
+    /// How many boxes to look through after the reference.
+    pub boxes: u32,
+    /// The parameter type: `&T` or `&mut T`.
+    pub to: Ty,
 }
 
 #[derive(Clone, Debug)]
@@ -125,6 +143,9 @@ pub struct Tables {
     pub pat_variant: HashMap<PatId, u32>,
     /// The local introduced by each binding pattern.
     pub pat_local: HashMap<PatId, LocalId>,
+    /// Call arguments that are passed as a different reference type, by
+    /// the argument expression.
+    pub coercions: HashMap<ExprId, Coercion>,
     /// Parsed format string of each `print`/`println`/`eprintln` call, keyed by the call.
     pub fmt: HashMap<ExprId, Vec<FmtPiece>>,
     pub main_fn: Option<FnId>,
```

- [ ] **Step 4: Run all checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets && cargo fmt --all -- --check`

Expected: all tests pass, including `bintree.fe`, `coercions.fe` and `mem_swap_replace.fe` under cc, tcc and the sanitizers, `coercion_errors.fe`, `mem_errors.fe`, `mem_moves.fe`, the sema tests `reference_coercions` and `std_mem`, the FIR pretty test `coercions_and_std_mem` and the validator test `checks_std_mem_calls`.

- [ ] **Step 5: Update the language documentation**

Add "Passing references to functions" and "Swapping and replacing values" to chapter 10, a binary search tree section to chapter 11, the reference-argument exception to chapter 2, the `std.mem` cases to the errors chapter, and the new status rows to the README.

Modify `docs/language/02-values-and-variables.md`:

```diff
diff --git a/docs/language/02-values-and-variables.md b/docs/language/02-values-and-variables.md
index 3488dd6..9ff4829 100644
--- a/docs/language/02-values-and-variables.md
+++ b/docs/language/02-values-and-variables.md
@@ -31,7 +31,7 @@ A literal that doesn't fit its type is an error (E0205): `let x: u8 = 256`. A mi
 
 ### No implicit conversions
 
-There is **no nil** and there are **no implicit conversions**. Both operands of an arithmetic operator must have the same type, so `a + b` with `a: u8` and `b: i32` is an error (E0202). Convert explicitly with an `as_` method:
+There is **no nil** and there are **no implicit conversions** between values. Both operands of an arithmetic operator must have the same type, so `a + b` with `a: u8` and `b: i32` is an error (E0202). Convert explicitly with an `as_` method:
 
 | Method | Converts to |
 |---|---|
@@ -49,7 +49,9 @@ The conversions behave like Rust's `as`:
 
 Other conversions, such as `bool` to `f64` or `char` to `f64`, are errors (E0226). A method call binds tighter than a minus sign, so `-5.0.as_u8()` means `-(5.0.as_u8())`; write `(-5.0).as_u8()`.
 
-Structs, enums, tuples, `String`, `Vec`, `Option` and `Result` are *planned*.
+The only automatic conversions are between reference types, for arguments: a `&mut T` can be passed where a `&T` is expected, for example (see [Passing references to functions](10-ownership.md#passing-references-to-functions)).
+
+Tuples, structs and enums have chapters of their own. `String`, `Vec`, `Option` and `Result` are *planned* (Plan 4).
 
 ## `let` and `var`
 
```

Modify `docs/language/10-ownership.md`:

````diff
diff --git a/docs/language/10-ownership.md b/docs/language/10-ownership.md
index 4e2d6c5..48b97ff 100644
--- a/docs/language/10-ownership.md
+++ b/docs/language/10-ownership.md
@@ -2,7 +2,7 @@
 
 Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call or `match` that made it.
 
-This chapter covers moves, `.clone()`, references, the aliasing rules, and drops, which free memory when its owner goes away. Boxes, the values that own heap memory, have [their own chapter](11-boxes.md).
+This chapter covers moves, `.clone()`, references, the aliasing rules, `std.mem.swap` and `std.mem.replace`, and drops, which free memory when its owner goes away. Boxes, the values that own heap memory, have [their own chapter](11-boxes.md).
 
 ## Moves
 
@@ -86,7 +86,11 @@ fn split(l: Line) -> Point {
 }
 ```
 
-To get the field anyway, copy it with `.clone()`, or take the whole value apart with a pattern: `let Line { a, b } = l` moves `l` and gives you both fields.
+To get the field anyway, there are three ways:
+
+- swap another value in with [`std.mem.replace`](#swapping-and-replacing-values): `let a = std.mem.replace(&mut l.a, Point { x: 0, y: 0 })`. This also works through a `&mut` reference;
+- copy it with `.clone()`;
+- take the whole value apart with a pattern: `let Line { a, b } = l` moves `l` and gives you both fields.
 
 A method that takes `self` by value moves its receiver, so it can't be called through a reference either (E0305). Call it on a copy: `r.clone().into_pair()`.
 
@@ -105,7 +109,7 @@ match s {
 
 After this `match`, `s` may have moved, so using it is E0301. If no arm binds a struct or enum by value, the value is left as it was and can be used afterwards. Matching on a reference never moves: its bindings are references (see [Matching on references](#matching-on-references)).
 
-A pattern can only take apart a whole variable, or a value computed on the spot such as a function result. Matching on a field (`match l.a`) with a pattern that would move is E0306, and matching on `*r` is E0305. Match on `&l.a` or `r` instead to bind references.
+A pattern can only take apart a whole variable, or a value computed on the spot such as a function result. Matching on a field (`match l.a`) with a pattern that would move is E0306, and matching on `*r` is E0305. Match on `&l.a` or `r` instead to bind references, or take the value out first: `match std.mem.replace(r, Shape.Empty) { ... }` (see [Swapping and replacing values](#swapping-and-replacing-values)).
 
 A `while let` that moves its value needs a new one before the next iteration:
 
@@ -187,7 +191,46 @@ fn move_point(p: &mut Point, dx: int) {
 }
 ```
 
-A `&mut T` parameter can be passed on to another function that takes `&mut T`, and it can call both `&self` and `&mut self` methods. A `&T` can only call `&self` methods.
+A `&mut T` parameter can be passed on to another function that takes `&mut T` or `&T`, and it can call both `&self` and `&mut self` methods. A `&T` can only call `&self` methods.
+
+### Passing references to functions
+
+Where a function, method or associated function takes `&T` or `&mut T`, an argument that is another kind of reference is converted automatically, as long as the conversion gives no more access than the argument had:
+
+| Argument | Can be passed as |
+|---|---|
+| `&mut T` | `&T` |
+| `&Box[T]` | `&T` |
+| `&mut Box[T]` | `&mut T` or `&T` |
+
+The box rows work through any number of boxes: a `&Box[Box[T]]` can be passed as `&T`. A `&T` can never be passed as `&mut T` (E0202).
+
+This is what makes recursive functions over [boxed trees](11-boxes.md#recursive-types) read naturally. Matching on a `&Tree` binds the subtrees as `&Box[Tree]` references, and they can be passed straight back to the function:
+
+```ferro
+type Tree enum {
+    Leaf
+    Node(left: Box[Tree], val: int, right: Box[Tree])
+}
+
+fn sum(t: &Tree) -> int {
+    match t {
+        Leaf => 0
+        Node(l, v, r) => sum(l) + v + sum(r)    // `l` and `r` are `&Box[Tree]`
+    }
+}
+
+fn show(p: &Point) { ... }
+
+fn grow(p: &mut Point, b: Box[Tree]) {
+    show(p)                // `&mut Point` passed as `&Point`
+    println("{}", sum(&b)) // `&Box[Tree]` passed as `&Tree`
+}
+```
+
+A converted argument is a new borrow of what the reference points to, of the kind the parameter asks for: passing `p: &mut Point` as `&Point` borrows `*p` shared for the call, so `show_both(p, p)` with two `&Point` parameters is fine. An explicit `&mut x` is a mutable borrow wherever it is passed, so `show_both(&mut x, &x)` is E0303; write `&x` when the call only reads.
+
+The conversions apply to call arguments only. Elsewhere, such as the value matched by `match`, write the borrow you need: `match &*b` or `match &**r`. Method receivers need no conversion: they already look through references and boxes.
 
 ### Mutable borrows need a mutable place
 
@@ -208,8 +251,6 @@ The parameter `n` itself can't be reassigned, because parameters are never `var`
 
 A value that isn't a place, such as `&5` or `&mut f()`, borrows a temporary that lives until the end of the call.
 
-There is no automatic conversion from `&mut T` to `&T` for arguments yet. To pass a `&mut T` parameter `r` where `&T` is expected, write `&*r`.
-
 ### Printing references
 
 `{}` and `{:?}` print what a reference points to, as in Rust: `println("{}", &x)` prints the value of `x`.
@@ -255,7 +296,7 @@ The same happens when the value matched is already a reference, such as a `&self
 
 A `&mut` reference is the only way to reach its place while it exists, and the place behind a `&` reference doesn't change while it exists. These are Rust's borrowing rules. Since references in Ferro live only for one call or one `match` arm, the compiler checks them without lifetimes, in two places.
 
-Two places *overlap* when one is part of the other: `p` and `p.x` overlap, `p.x` and `p.y` don't, and `r.x` (with `r: &Point`) is part of `*r`. A reference passed as an argument borrows what it points to, with its own mutability.
+Two places *overlap* when one is part of the other: `p` and `p.x` overlap, `p.x` and `p.y` don't, and `r.x` (with `r: &Point`) is part of `*r`. A reference passed as an argument borrows what it points to, with its own mutability, or with the parameter's if it is [converted](#passing-references-to-functions): a `&mut` passed as `&T` borrows shared.
 
 ### Within one call (E0303)
 
@@ -279,7 +320,7 @@ grow(&mut p, p.x)              // error[E0303]: `p.x` is read while `p` is borro
 This covers functions, methods, associated functions and built-ins:
 
 - **Receivers.** A method's `self` is its first argument, so `a.absorb(&mut a)` and `a.take_from(&a)` (with `&mut self`) are E0303. The other arguments may still read the receiver, because they are evaluated before the method borrows it: `p.set_x(p.x + 1)` is fine.
-- **`&mut` parameters.** Passing the same `&mut` reference twice is E0303: `swap(r, r)`.
+- **`&mut` parameters.** Passing the same `&mut` reference twice as `&mut` is E0303: `swap(r, r)`. Passing it twice as `&T` is fine.
 - **Printing.** `print`, `println` and `eprintln` borrow their arguments, so `println("{:?} {}", p, { p = q; 1 })` is E0303: `p` would be printed after it changed.
 - **Nested calls.** A borrow made inside a nested call ends when that call returns, because no function returns a reference. `add(bump(&mut n), &mut n)` is fine: `bump` is done with `n` before the second argument borrows it. Order matters the other way round: in `add(&mut n, bump(&mut n))`, the first borrow is still live when `bump` runs.
 
@@ -325,6 +366,52 @@ t = Tree.Leaf                  // fine: the arm is over
 
 The check is conservative: the whole matched place is borrowed, not just the part a binding points to. Arms whose bindings are all copies (scalar fields) don't borrow anything, so they may change the matched place. With `&` bindings, reading the matched place, borrowing it `&` again and printing it are all fine.
 
+## Swapping and replacing values
+
+Only whole variables move, so a struct can't be moved out of a field, out of a box, or out from behind a `&mut` reference. Two functions move such values by leaving another valid value in their place:
+
+- `std.mem.swap(&mut a, &mut b)` exchanges two values of the same type.
+- `std.mem.replace(&mut place, value)` puts `value` in `place` and returns the value that was there.
+
+```ferro
+type Named struct {
+    id: int
+    at: Box[Point]
+}
+
+fn main() {
+    var x = 1
+    var y = 2
+    std.mem.swap(&mut x, &mut y)                                  // x is 2, y is 1
+
+    var n = Named { id: 1, at: Box.new(Point { x: 3, y: 4 }) }
+    let at = std.mem.replace(&mut n.at, Box.new(Point { x: 0, y: 0 }))
+    println("{:?} {:?}", at, n)   // Point { x: 3, y: 4 } Named { id: 1, at: Point { x: 0, y: 0 } }
+}
+```
+
+Through a `&mut` parameter, `replace` takes the whole value out, so it can be rebuilt and put back:
+
+```ferro
+type List enum {
+    Cons(head: int, tail: Box[List])
+    Nil
+}
+
+fn push_front(l: &mut List, v: int) {
+    let old = std.mem.replace(l, List.Nil)
+    *l = List.Cons(v, Box.new(old))
+}
+```
+
+Nothing is dropped by either function: values only change places. The value `replace` returns is dropped like any other if you don't keep it, so `std.mem.replace(&mut n.at, b)` on a line of its own frees the old box.
+
+The type `T` comes from the first argument, which must be a `&mut T` (E0202 for a `&T` or a value, E0302 for a place that isn't mutable). The second argument of `swap` is converted like any [reference argument](#passing-references-to-functions), so `std.mem.swap(&mut point, &mut boxed_point)` works.
+
+Both are calls, so the [aliasing rules](#within-one-call-e0303) apply: the two arguments can't overlap. `std.mem.swap(&mut a, &mut a)` and `std.mem.replace(&mut p, p)` are E0303, while `std.mem.swap(&mut p.x, &mut p.y)` swaps two different fields.
+
+`std` is not a module you can use on its own: its functions are always called by their full path. `std` by itself is E0201, and so is a module other than `std.mem`. A function that `std.mem` doesn't have is E0225. `std.mem.take`, which leaves an empty value behind, is *planned* along with `String`, `Vec` and `Option` (Plan 4).
+
 ## Drops
 
 When the owner of a value goes away, the value is *dropped*: every box it holds is freed, along with what the box holds. There is no garbage collector and no manual freeing; the compiler inserts the drops. Only boxes own memory today; `String` and `Vec` will too (Plan 4).
````

Modify `docs/language/11-boxes.md`:

````diff
diff --git a/docs/language/11-boxes.md b/docs/language/11-boxes.md
index cc2942a..72f5ab9 100644
--- a/docs/language/11-boxes.md
+++ b/docs/language/11-boxes.md
@@ -17,7 +17,7 @@ fn main() {
 - **Reading.** `*b` reads the value if its type is Copy (scalars and tuples of them).
 - **Writing.** `*b = v` and `*b += v` change the value in place. As with fields, this needs `var b`, or a box reached through a `&mut` reference.
 - **Taking the value out.** `Box.into_inner(b)` moves the value out and frees the box. The box `b` moves into the call, so it can't be used afterwards (E0301).
-- **Moving out with `*`.** Moving a struct, enum or box out of a box with `*b` is E0306. Use `Box.into_inner(b)`, or copy it with `(*b).clone()`.
+- **Moving out with `*`.** Moving a struct, enum or box out of a box with `*b` is E0306. Use `Box.into_inner(b)`, swap another value in with `std.mem.replace(&mut *b, v)` (see [Swapping and replacing values](10-ownership.md#swapping-and-replacing-values)), or copy it with `(*b).clone()`.
 - **Printing.** `{}` and `{:?}` print the value inside the box, as in Rust.
 
 The type in a `let` annotation flows into `Box.new`: `let b: Box[u8] = Box.new(200)` boxes a `u8`.
@@ -51,7 +51,7 @@ fn main() {
 
 A method that takes `self` by value can't be called on a box: that would move the value out of it (E0306). Write `Box.into_inner(b).method()`.
 
-To pass the value in a box to a function that takes `&T`, write `&*b`, or `&**r` for `r: &Box[T]`. Automatic conversion from `&Box[T]` to `&T` is *planned*.
+A box can be passed where a reference to its contents is expected: `&b` (with `b: Box[T]`) or a `r: &Box[T]` can be passed to a `&T` parameter, and `&mut b` to a `&mut T` parameter. See [Passing references to functions](10-ownership.md#passing-references-to-functions).
 
 ## Recursive types
 
@@ -65,7 +65,7 @@ type List enum {
 
 fn sum(l: &List) -> int {
     match l {
-        Cons(head, tail) => head + sum(&**tail)
+        Cons(head, tail) => head + sum(tail)    // `tail` is a `&Box[List]`
         Nil => 0
     }
 }
@@ -94,6 +94,79 @@ impl Tree {
 }
 ```
 
+## A binary search tree
+
+Putting it together: a tree that is built by value, changed in place, and read through references.
+
+```ferro
+type Tree enum {
+    Leaf
+    Node(left: Box[Tree], val: int, right: Box[Tree])
+}
+
+// Takes the tree and returns a new one that holds `v`.
+fn insert(t: Tree, v: int) -> Tree {
+    match t {
+        Leaf => Node(Box.new(Leaf), v, Box.new(Leaf))
+        Node(l, x, r) => {
+            if v < x {
+                Node(Box.new(insert(Box.into_inner(l), v)), x, r)
+            } else {
+                Node(l, x, Box.new(insert(Box.into_inner(r), v)))
+            }
+        }
+    }
+}
+
+// The same, in place: the tree is moved out from behind `t`, and the new
+// one is put back.
+fn insert_at(t: &mut Tree, v: int) {
+    let old = std.mem.replace(t, Leaf)
+    *t = insert(old, v)
+}
+
+fn contains(t: &Tree, v: int) -> bool {
+    match t {
+        Leaf => false
+        Node(l, x, r) => {
+            if v < x {
+                contains(l, v)      // `l` is a `&Box[Tree]`, passed as `&Tree`
+            } else if v > x {
+                contains(r, v)
+            } else {
+                true
+            }
+        }
+    }
+}
+
+fn walk(t: &Tree) {
+    match t {
+        Leaf => {}
+        Node(l, v, r) => {
+            walk(l)
+            print("{} ", v)
+            walk(r)
+        }
+    }
+}
+
+fn main() {
+    var t = Tree.Leaf
+    t = insert(t, 5)
+    t = insert(t, 2)
+    insert_at(&mut t, 8)
+    let copy = t.clone()          // a deep copy: every node is new
+    insert_at(&mut t, 1)
+    walk(&t)                      // 1 2 5 8
+    println("")
+    println("{} {}", contains(&t, 1), contains(&copy, 1))   // true false
+    println("{:?}", copy)         // Node(Node(Leaf, 2, Leaf), 5, Node(Leaf, 8, Leaf))
+}
+```
+
+When the tree is dropped at the end of `main`, every node is freed with it. [`tests/run/bintree.fe`](../../tests/run/bintree.fe) is a longer version of this program.
+
 ## Patterns and boxes
 
 Patterns don't look into boxes. A box is matched as a whole, by `_` or by a variable. To match what is inside, match on `*b`, or on `&*b` to bind references:
````

Modify `docs/language/13-errors.md`:

```diff
diff --git a/docs/language/13-errors.md b/docs/language/13-errors.md
index 96aa155..d9f147a 100644
--- a/docs/language/13-errors.md
+++ b/docs/language/13-errors.md
@@ -36,8 +36,8 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 
 | Code | Meaning |
 |---|---|
-| E0201 | Unknown variable or function name |
-| E0202 | Mismatched types: the message says what was expected and what was found |
+| E0201 | Unknown variable or function name. Also `std` used on its own (`let s = std`), or a module of `std` other than `std.mem` (`std.io.read()`): `std` functions are called by their full path, `std.mem.swap(...)` |
+| E0202 | Mismatched types: the message says what was expected and what was found. For references passed to functions, only `&mut T` to `&T` and references to boxes to references to their contents are converted; a `&T` passed where `&mut T` is expected is E0202, and so is a first argument to `std.mem.swap`/`replace` that isn't a `&mut` |
 | E0203 | Wrong number of arguments in a function call |
 | E0204 | Unknown type name |
 | E0205 | An integer literal out of range for its type, e.g. `let x: u8 = 256` |
@@ -58,7 +58,7 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 | E0221 | A struct literal, or a struct pattern without `..`, that leaves out some fields |
 | E0223 | A struct literal or struct pattern that gives the same field twice |
 | E0224 | A field that doesn't exist, in a field access, struct literal or struct pattern |
-| E0225 | Calling a method or associated function that doesn't exist |
+| E0225 | Calling a method or associated function that doesn't exist, or a function that `std.mem` doesn't have (`std.mem.take` is planned) |
 | E0226 | An `as_` conversion that isn't allowed, e.g. `true.as_f64()` |
 | E0228 | A struct, or an enum variant, that declares the same field twice |
 | E0229 | A struct or enum that contains itself directly, so its size would be infinite. Hold the inner value in a box: `next: Box[Node]` |
@@ -77,10 +77,10 @@ Warnings (codes starting with `W`) print the same way, but with `warning[...]`.
 |---|---|
 | E0301 | Using a value after it has been moved: read, borrowed, printed, matched, moved again, or a field of it assigned. Also reported when the move happens on only some paths (in one branch of an `if`, or in an earlier iteration of a loop). Assign the variable a new value first, or move a `.clone()` |
 | E0302 | Changing something you may not modify: `&mut x` or a `&mut self` method call on a `let` variable, or on something reached through a `&` reference; assigning through a `&` reference (`*r = 1`, `r.x = 1`, `self.x = 1` in a `&self` method) |
-| E0303 | Arguments of one call that borrow overlapping places in conflicting ways: a place borrowed `&mut` and also borrowed, read, moved or assigned by another argument (`swap(&mut a, &mut a)`, `grow(&mut p, p.x)`, `a.absorb(&mut a)`, the same `&mut` parameter passed twice), or a place borrowed `&` and also borrowed `&mut`, moved or assigned (`show(&p, p)`, `println("{} {}", n, { n = 2; 1 })`). Different fields don't overlap |
+| E0303 | Arguments of one call that borrow overlapping places in conflicting ways: a place borrowed `&mut` and also borrowed, read, moved or assigned by another argument (`swap(&mut a, &mut a)`, `grow(&mut p, p.x)`, `a.absorb(&mut a)`, the same `&mut` parameter passed twice), or a place borrowed `&` and also borrowed `&mut`, moved or assigned (`show(&p, p)`, `println("{} {}", n, { n = 2; 1 })`). The same applies to `std.mem.swap(&mut a, &mut a)` and `std.mem.replace(&mut p, p)`. A `&mut` reference passed as `&T` borrows shared; an explicit `&mut x` borrows mutably wherever it is passed. Different fields don't overlap |
 | E0304 | Changing a place while the bindings of a `match`, `if let` or `while let` arm borrow from it: moving it, assigning to it, borrowing it `&mut` (also through a `&mut self` method or by passing the matched `&mut` reference on), or, when the bindings are `&mut`, borrowing or printing it. Change it through the bindings, or after the arm |
-| E0305 | Moving a struct or enum out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference, or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value |
-| E0306 | Moving a struct, enum or box out of a field of a value (`p.name`, `t.0`, `f().0`) or out of a box (`*b`, or calling a by-value `self` method on a box), including a `match`, `if let`, `while let` or `let` pattern on a field or on `*b` that binds a struct or enum by value. Copy the field with `.clone()`, take the whole value apart with a pattern, match on `&p.name`, or take a box's value out with `Box.into_inner(b)` |
+| E0305 | Moving a struct or enum out of a reference: `*r`, `r.field` with `r: &T`, `self.field` in a `&self` method, calling a by-value `self` method through a reference, or a `match`/`if let`/`while let` on `*r` whose pattern binds a struct or enum by value. Through a `&mut` reference, take the value out with `std.mem.replace(r, new_value)` |
+| E0306 | Moving a struct, enum or box out of a field of a value (`p.name`, `t.0`, `f().0`) or out of a box (`*b`, or calling a by-value `self` method on a box), including a `match`, `if let`, `while let` or `let` pattern on a field or on `*b` that binds a struct or enum by value. Swap another value in with `std.mem.replace(&mut p.name, new_value)`, copy the field with `.clone()`, take the whole value apart with a pattern, match on `&p.name`, or take a box's value out with `Box.into_inner(b)` |
 | E0307 | A `match` guard that moves a variable bound by its own arm, e.g. `Some(p) if consume(p)`. Borrow it in the guard instead |
 | E0310 | A reference where references can't go: a `&` type anywhere but the whole type of a parameter (return types, fields, `let` annotations, tuples, `&&T`, `Box[&T]`); `&x` anywhere but a call argument or a `match`/`if let`/`while let` scrutinee; a `let`/`var` variable or a tuple that would hold a reference |
 
```

Modify `docs/language/README.md`:

```diff
diff --git a/docs/language/README.md b/docs/language/README.md
index db78a97..a299214 100644
--- a/docs/language/README.md
+++ b/docs/language/README.md
@@ -38,8 +38,8 @@ $ ferro run fib.fe
 7. [Structs and methods](07-structs-and-methods.md): declaring structs, literals, fields, `impl`, methods, `Self`
 8. [Enums](08-enums.md): declaring enums, variants with fields, building enum values
 9. [Pattern matching](09-pattern-matching.md): `match`, pattern forms, guards, `|`, `if let`, `while let`, patterns in `let`, exhaustiveness
-10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, where references can be, matching on references, aliasing rules, drops
-11. [Boxes](11-boxes.md): `Box[T]`, `*b`, `Box.into_inner`, recursive types, deep `.clone()`
+10. [Ownership and references](10-ownership.md): moves, `.clone()`, `&T` and `&mut T`, `&`, `*`, automatic dereferencing, reference conversions at calls, where references can be, matching on references, aliasing rules, `std.mem.swap` and `std.mem.replace`, drops
+11. [Boxes](11-boxes.md): `Box[T]`, `*b`, `Box.into_inner`, recursive types, a binary search tree, deep `.clone()`
 12. [The `ferro` tool](12-the-ferro-tool.md): `run`, `build`, `check`, and their flags
 13. [Error reference](13-errors.md): every compiler error code and what it means
 
@@ -58,11 +58,12 @@ $ ferro run fib.fe
 | Enums with data | Implemented |
 | `match`, `if let`, `while let`, all pattern forms | Implemented |
 | Exhaustiveness and unreachable-arm checking | Implemented |
-| References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references | Implemented |
-| Moves, use-after-move checks, `.clone()` | Implemented |
+| Ownership: moves, use-after-move checks, `.clone()` | Implemented |
+| References (`&T`, `&mut T`) as parameters, `&`/`*`, auto-deref, matching on references, conversions at calls | Implemented |
 | Aliasing checks | Implemented |
 | `Box[T]`, recursive types, deterministic drops | Implemented |
-| `String`, `Vec`, `Option`, `Result`, `?`, `for` | Planned (Plan 4) |
+| `std.mem.swap`, `std.mem.replace` | Implemented |
+| `String`, `Vec`, `Option`, `Result`, `?`, `for`, `std.mem.take` | Planned (Plan 4) |
 | Traits, generics, closures | Planned (v0.2) |
 | Packages, `ferro test`, `ferro fmt` | Planned (v0.3) |
 | Goroutines and channels | Planned (v0.4) |
```

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: reference coercions at calls, std.mem.swap/replace, binary tree program"
```

---

## Done criteria for Plan 3

- [ ] All five tasks are committed, each with its tests and docs.
- [ ] `cargo test --workspace` passes: run tests (cc and, if installed, tcc), sanitized run tests with no leaks, double frees or other sanitizer reports, fail tests, and unit tests (including the `ferro_borrowck` ones).
- [ ] `CC=clang cargo test -p ferro_tests` passes too.
- [ ] `cargo clippy --workspace --all-targets` reports nothing and `cargo fmt --all -- --check` is clean.
- [ ] Every error code the compiler can emit, including E0236, E0301–E0307 and E0310, is listed in `docs/language/13-errors.md`.
- [ ] `docs/language/README.md` lists chapters 10 (ownership) and 11 (boxes), and its status table marks moves and `.clone()`, references, aliasing checks, `Box[T]` with drops, and `std.mem.swap`/`replace` as implemented, with `std.mem.take` in the Plan 4 row.
- [ ] `tests/run/bintree.fe` (a binary search tree of boxes: insert, sum, depth, clone, `{:?}`) passes under the sanitizers.
