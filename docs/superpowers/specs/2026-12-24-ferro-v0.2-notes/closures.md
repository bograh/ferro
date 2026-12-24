# Closures and function values (draft for the v0.2 spec)

> Background for the [v0.2 design spec](../2026-12-24-ferro-v0.2-design.md), written before it. Where the two differ, the spec wins. Line numbers refer to commit 70a1cb4.

Paths are relative to `crates/` unless they start with `web/`.
Status: design only. No closure code exists yet. "Checked" means I ran it; everything else is from reading the code.

## 0. Summary

```ferro
fn apply(f: &fn(int) -> int, x: int) -> int { f(x) }      // may only call f
fn each(v: &Vec[String], f: &mut fn(&String)) { for s in v { f(s) } }   // f may change what it captured
fn adder(n: int) -> fn(int) -> int { fn(x) => x + n }     // an owned function value

fn main() {
    var total = 0
    let names = vec["a", "bb"]
    each(&names, fn(s) => total += s.len())   // borrows `total`
    println("{}", total)                      // 3
    println("{}", apply(double, 4))           // a named function
    let add5 = adder(5)                       // owns its copy of `n`
    println("{}", apply(&add5, 1))            // 6
}
```

| Type | Where it can be written | What it is |
|---|---|---|
| `fn(A) -> B` | anywhere a type can | an owned function value; calling it changes nothing it captured |
| `mut fn(A) -> B` | anywhere a type can | an owned function value; calling it may change what it captured |
| `&fn(A) -> B` | parameters only | a borrowed function; call it or pass it on |
| `&mut fn(A) -> B` | parameters only | the same, and calling it may change what it captured |

The whole model in three sentences:

1. `&` on a function parameter means what `&` always means in Ferro: borrowed for this call, can't be stored (E0310). So a literal passed to it may borrow its captures.
2. Without `&`, the function is an owned value like a `String`, so a literal owns its captures.
3. `mut` means "calling it needs exclusive access". `&mut fn` reads as "a borrowed `mut fn`".

## 1. Literal syntax

**Decision: `fn(x) => expr` and `fn(x) { block }`.**

```ferro
xs.map(fn(x) => x * 2)
xs.map(fn(x: int) => x * 2)
people.sort_by(fn(a, b) => a.age < b.age)
let parse = fn(s: &String) -> Result[int, String] {
    let n = s.parse_int()?
    Ok(n * 2)
}
o.unwrap_or_else(fn() => 0)
```

- Parameters are names (or `_`), each with an optional type. An unannotated type comes from the expected function type; if there is none it is E0237.
- `=>` takes one expression, including an assignment (`fn(x) => total += x`), because `parse_expr` covers assignments (`ferro_syntax/src/parser.rs:938-957`).
- The block form may have `-> T`. The `=>` form may not, to avoid `-> T =>`.
- `|x| ...` gives E0102 with the hint "closures are written `fn(x) => ...`".

| | `\|x\| x + 1` | `fn(x) => x + 1` | `x => x + 1` |
|---|---|---|---|
| Parser conflict | None. `\|` can't start an expression today (`parser.rs:1155`, E0102, checked). No-parameter closures need `\|\|` split, like `&&` in `parse_ref` (1019). Parameters must use `parse_pattern_alt` (709), since `parse_pattern` (690) takes `\|` | None. `fn` can't start an expression or a type today (E0102, E0101, checked) | **Real conflict.** A guard is `if` + `parse_expr` + `=>` (`parse_arm`, 896-901), so `A(n) if ready => n` would read `ready => n` as a closure. That program is valid today (checked) |
| Reads like | nothing else in Ferro | the declaration, the type `fn(int) -> int`, and v0.4's `go fn() {...}` | match arms |
| Cost | shortest; `\|\|` looks like "or" | 4 more characters | ruled out |

**Why `fn`:** one keyword for declarations, types, literals and goroutines, and the block form is a declaration without its name.

Parser work:

- `parse_primary` (1155) and `parse_type` (467) each get a `Fn` case. `mut` is a contextual identifier (`is_mut`, 406), so `mut fn` in `parse_type` is "`mut` followed by `Fn`". `&mut fn(..)` already splits correctly through `eat_mut` (411).
- `=>` already continues the line in the lexer (`token.rs`, `continues_line`), so the body may start on the next line.
- **Recovery must change.** `recover_item` (165) and `recover_in_impl` (196) skip to the next `fn` token. Once bodies contain `fn(`, they would restart inside a body and print follow-on errors. They must stop only at `Fn` followed by an identifier.
- `fn helper() {}` inside a body: E0102 with the hint "bind a closure instead: `let helper = fn() { ... }`".
- With generics, `f[fn(int) -> int](x)` would put a type where `parse_postfix` (1067) parses an index expression. The generics design has to cover this if it allows explicit type arguments in calls.

## 2. Function types and calls

**Decision: one type constructor with a `mut` flag; calls go through a pointer.**

Rust's three traits map onto things Ferro already has:

| Rust | Ferro |
|---|---|
| `&dyn Fn` / `Box<dyn Fn>` | `&fn` / `fn` |
| `&mut dyn FnMut` / `Box<dyn FnMut>` | `&mut fn` / `mut fn` |
| `FnOnce` | no type. Only library methods that the compiler knows call their argument at most once (section 9), and v0.4's `go` |

Why each piece is needed:

- **Why `&` against no `&`:** it is the only thing that tells the caller whether the closure may be stored. It uses the rule users already know, and E0310 already enforces it.
- **Why `mut` can't be dropped:** without it, a closure that changes its captures could run again while it is already running, and that corrupts memory (attack 4). The alternative is a "running" flag checked on each call. That turns a compile error into a panic, and it would have to be atomic in v0.4.
- **Why no `once fn`:** the common cases are `Option`/`Result` methods, which the compiler knows. In a user function the closure can use `.clone()` or `std.mem.take`. It can be added later without breaking anything.
- **Why a pointer call, not specialization:** a function taking a closure is compiled once, not once per closure. All closures of one type fit in one `Vec`, an `if` can pick between two, and a `dyn` trait method can take one. Built-in methods are expanded in place and call a literal directly, so the C compiler can inline them in release builds.

### 2.1 A borrowed function must not be an ordinary reference

This is the most important soundness point. If `&mut fn()` were `TyKind::Ref(true, Fn)`, a borrowed closure could escape:

- `std.mem.swap(a, b)` with `a: &mut fn()` and `b: &mut fn()` would move a borrowed closure into a caller's owned variable;
- a generic `fn exchange[T](a: &mut T, b: &mut T)` with `T = fn()` would do the same;
- `f.clone()` would turn a borrowed closure into an owned one.

So add two kinds in `ferro_sema/src/ty.rs`:

- `TyKind::Fn { mutable, params, ret }`: owned. `is_copy` false, `needs_drop` true, `contains_ref` false (its parameter types may be references, but it holds none).
- `TyKind::FnRef { mutable, params, ret }`: what `&fn(..)` and `&mut fn(..)` resolve to. `is_copy` true, `needs_drop` false, **`contains_ref` true**, and `pointee`/`deref_target` return `None`.

`contains_ref` makes the existing E0310 checks reject `let g = f`, `(f, 1)`, `vec[f]` and `Some(f)` (`own.rs:243-324`) with no new code. `pointee == None` makes `*f` and `std.mem.*` reject it.

`Ref(_, Fn)` still arises from `for h in &handlers`, `match &opt { Some(f) => .. }`, and `&T` with `T = fn()`. It points at an owned function and is safe. Print it as `&(fn() -> int)` so messages can tell the two apart.

**Requirement on generics:** a type argument is never a reference or a borrowed function.

### 2.2 Conversions

| Argument | Accepted for |
|---|---|
| a named function | every function type |
| a literal, directly as the argument | every function type, with the capture mode the type gives |
| `&f`, `f: fn` | `&fn`, `&mut fn` |
| `&mut f`, `f: fn` or `mut fn` | `&mut fn` |
| `f: &fn` passed on | `&fn`, `&mut fn` |
| `f: &mut fn` passed on | `&mut fn` **only** |
| owned `fn` | `fn`, `mut fn` |

`&mut fn` to `&fn` is not allowed, although `&mut T` to `&T` is (`expr.rs:958`, `ref_coercion`). A `&fn` promises that nested calls are harmless, and a `&mut fn` can't promise that (attack 5). Otherwise parameter and result types must match exactly.

### 2.3 What can be called

- `f(x)`, `v[i](x)`, `make()(x)`, and `h.cb(x)` for a field `cb` of function type. `h.cb(x)` parses as a method call and is E0225 today (checked), so `method_call` (`expr.rs:1092`) looks for a method first, then such a field. A type that has both under one name is E0212.
- Calls look through references and boxes, and through `Rc` for non-`mut` functions.
- Calling a `mut fn` needs a mutable place: a `var`, or reached through `&mut`. Otherwise E0302, using the existing `check_mut_borrow` (`expr.rs:1464`).
- Arguments are evaluated first and the callee is read last, so `f(f(1))` works for `f: &mut fn(int) -> int`.
- `{:?}` prints a function value as `<fn>`. `{}` is E0218 and `==` is E0219, as for other types without them.

## 3. Captures

**Decision: the user marks nothing; the destination decides.**

| Literal is | Captured variable | Mode |
|---|---|---|
| directly an argument for a `&fn`/`&mut fn` parameter ("borrowing") | Copy, only read | copied (can't be told apart from a borrow, and faster) |
| | anything else | borrowed, `&` or `&mut` by use |
| | itself a reference (`self`, `r: &T`, a loop variable, a `&fn`) | the reference is copied into the closure |
| anywhere else: `let`, a field, `return`, `vec[..]`, a `fn` parameter, a generic `T` ("owning") | not Copy | moved |
| | Copy, only read | copied |
| | Copy, **changed by the closure** | **moved** (see below) |
| | itself a reference or a borrowed function | **E0310** |

- **This refines a decided point.** "Passed directly as a call argument may borrow" holds only when the parameter is `&fn` or `&mut fn`. Passed to a `fn` parameter, a literal must own its captures, because the callee may store it.
- **"Directly" is strict.** A borrowing literal inside a block or `if` in the argument is E0310, like `&x` there today (`escapes_in` passes `allowed = false` down, `own.rs:96-162`).
- **A changed Copy capture counts as moved.** Otherwise this prints 0 without a warning:

  ```ferro
  var total = 0
  var add = fn(x: int) { total += x }   // owns its captures
  add(5)
  println("{}", total)                  // E0301 with this rule; prints 0 without it
  ```

  The counter still works: `fn counter() -> mut fn() -> int { var n = 0; fn() { n += 1; n } }`.
- **Whole variables are captured, but conflicts are checked per field.** An owning closure that uses `p.x` takes all of `p`, since Ferro never moves part of a variable (E0306). A borrowing closure stores a pointer to all of `p`, but section 4 compares the exact paths it uses. So `self.items.map(fn(x) => x * self.scale)` works with no per-field capture code.
- **References.** `self` in an owning closure is E0310, with the hint to copy out what it needs first: `let scale = self.scale`.
- **Kind.** A literal is `mut` if its body assigns to, or borrows `&mut`, anything reached from a capture. Calling a captured `mut fn` counts. If the expected type is not `mut`, report E0302 at the change: "this closure can't change `total`, because `apply` takes `&fn(int)`", with the hint `&mut fn(int)`.
- **The result can't be a reference (E0310).** The result type is inferred, so `resolve_type_at` never sees it and this needs its own check. Without it, `names.map(fn(n) => n)` builds a `Vec[&String]` (attack 10).

**How sema does it.** Closure bodies keep naming the outer `LocalId`s, so `place_mutability` (`expr.rs:448`), E0208 and E0302 work unchanged. `LocalInfo` (`tables.rs:281`) gets a `depth: u32`, the number of closures around the declaration. A variable is captured by a closure at depth `d` if its own depth is less than `d`.

```rust
pub struct ClosureInfo {
    pub params: Vec<LocalId>,
    pub ret: Ty,
    pub mutable: bool,
    pub mode: Mode,              // Borrow, Own, Once
    pub captures: Vec<Capture>,  // in order of first use: { local, how: Copy | Ref | RefMut | Move, span }
}
// Tables::closures: HashMap<ExprId, ClosureInfo>
```

## 4. Aliasing rules

**Decision: a borrowing literal acts as an argument that borrows everything its body uses. No new kind of rule.**

`Uses` (`own/alias.rs:365`) already lists the places an expression touches. The rules:

- **C1 (literal as an argument, E0303).** Each access in the body to a variable from outside the closure becomes an access of that argument, and it *lasts for the whole call*. For comparing arguments, `Read` counts as `Shared` and `Assign` as `Mut`, since the callee may run the closure at any time.
- **C2 (callee, E0303).** Calling a function value borrows the callee's place until the call returns: `Shared` for `fn`/`&fn`, `Mut` for `mut fn`/`&mut fn`. It comes last in evaluation order. Both kinds matter: for `r.f(&mut r)`, the `Shared` borrow stops the function from being freed while it runs (attack 13).
- **C3 (passing a function on, E0303).** `f: &mut fn` as an argument lends `*f` as `Mut`; `f: &fn` lends it `Shared`, whatever the parameter type.
- **C4 (inside an arm or a loop, E0304).** Accesses in a closure body count as made where the literal is written, with their *original* kind. An owning literal counts as a `Move` (or `Read`) of each captured variable there.
- **C5 (inside the body).** The body is checked on its own as well, like any block.
- **C6 (nested closures).** An inner literal's outside accesses are also the outer literal's. An inner *owning* literal that takes a variable from outside the outer closure is a move inside the outer body, so section 5 applies.

Re-entrancy follows from these. To run a closure while it is running you need a second way to reach it:

- a borrowed `&mut fn` can be reached by only one name per call (C1, C3);
- an owned `mut fn` can't be called through `&` or `Rc` (E0302);
- a non-`mut` function may nest freely, because it changes nothing.

Changes in `own/alias.rs`:

| Where | Change |
|---|---|
| `value` (439) | First, handle a literal: run a new `Uses` on the body, then push each use with `lasting = self.lasting`. For an owning literal, push `Move`/`Read` per capture. Handle `FnRef` beside `pointee` |
| `push` (383) | It sets `lasting` only for borrows (389); captured `Read`/`Assign`/`Move` must be able to last |
| `call_conflicts` (1268) | Treat a lasting `Read` as `Shared` and a lasting `Assign` as `Mut` |
| `call` (1057) | Returns at once unless the callee is a named function or a builtin (1058-1065). Add function values, with the callee as the last entry of `per_arg` |
| `method_call` (1083) | **`_ => return` at 1107 skips the check for any method not listed.** Every new callback method must be listed |
| `method_receiver` (731) | A by-value receiver for `filter` |
| `ref_sources` (225), `ref_binding` (195), `scrutinee` (554), `held` (1174), `matched_place` (1043) | They recognise references by `pointee`/`TyKind::Ref`; add `FnRef` |
| `parts`, `children`, `expr`, `breaks_with_ref` | A closure case. The matches are exhaustive, so the compiler points these out |

`v.map(fn(x) { v.push(x); x })`: the receiver is a lasting `Shared` use of `v` and the literal has a lasting `Mut` use of `v`, so `conflicts` gives E0303. The two-phase exception (1272) covers only uses that end before the call, so it doesn't let this through.

```
error[E0303]: cannot borrow `v` as mutable because it is also borrowed as shared in the same call
  |
4 |     v.map(fn(x) { v.push(x); x })
  |     -             ^ mutable borrow here, inside the closure
  |     `map` borrows `v` as shared for `self`
  = note: `map` may run the closure at any time until it returns
```

## 5. Moves and drops

- **Moving a capture out of a closure that may run again: E0311 (new).** This covers every literal except those passed to a call-once library method. Hint: `.clone()`, `std.mem.take(&mut s)`, or `std.mem.replace`.

  ```ferro
  fn twice(f: &fn() -> String) { f(); f() }
  twice(fn() => name)      // E0311: cannot move `name` out of a closure that can run more than once
  ```

  `MoveCheck::move_out` (`own.rs:423`) reports it where it currently accepts any whole local (442), using `LocalInfo.depth`.
- **Using a variable after an owning closure took it: E0301**, from the existing dataflow. The literal lowers to a `Move` of each captured local, marked at its first use in the body. `Effect::Move` ignores the type (`ferro_borrowck/src/init.rs:83`), so moved Copy variables work. Only the note in `moved_error` ("which is moved, not copied", `check.rs:60`) needs a second version.
- **In a loop**, an owning literal that takes an outer non-Copy variable is E0301, "in an earlier iteration".
- **Drops.** Captures are dropped with the function value, in capture order. A borrowing closure owns nothing. A call-once closure that runs drops its captures at the end of its body; one that doesn't run drops them at the end of the statement.
- **`.clone()` on a function value, or on anything that holds one: E0241 (new).** Copying needs a copy routine per closure, and there may be captures that can't be copied (`Box[dyn Trait]`). Hint: share it with `Rc[fn(..)]`. This ends "`.clone()` is available on every type" (`expr.rs:1158` accepts everything today), so agree on one rule with the traits design.

## 6. `return`, `?`, `break`, `continue`

- `return` and `?` leave the closure, not the function around it. The closure's result type is the target.
- An unknown result type is joined from the tail and the `return`s, the way `break` values are (`LoopCx::break_ty`, `check.rs:76`). `?` needs to know the type first; if it doesn't, E0237 with the hint to write `fn(s) -> Result[int, String] { ... }`.
- `break` and `continue` can't cross a closure: E0209, with the note "a closure is a function of its own".
- To do this, save and replace `ret_ty`, `ret_span` and `loops` (`check.rs:97-100`) around the body. Messages that say "this function returns" (`option.rs`, `try_expr`) need a closure version.

## 7. Named functions and methods as values

- `double` is a value of type `fn(int) -> int`. Pass it bare; it needs no `&`.
- `Shape.area` is `fn(&Shape) -> f64`: the receiver becomes the first parameter. `Shape.new` works the same way. In `Field` checking (`expr.rs:128`), try variants first, then methods. A struct name there is E0201 today (checked).
- E0207 stays, with better hints, for builtins (`println`), methods of built-in types (`String.len`), and a method of a value without a call (`p.area`; hint `fn() => p.area()`).
- A variant constructor as a function (`o.map(Circle)`) is left out; write `fn(r) => Circle(r)`.
- A generic function as a value takes its type arguments from the expected function type; without one, E0237.

## 8. Lowering, C and build cost

### 8.1 Representation

Checked with a hand-written prototype on gcc and clang (both `-O1` with ASan and UBSan; clang also with `-fsanitize=function`), gcc `-O2`, and tcc 0.9.27. The function-pointer types mention structs that are defined later, and every compiler accepts that. So, like `Vec`, function types have no components to order (`types.rs:113`).

```c
struct ferro_fnref7 { int64_t (*call)(void *, int64_t); void *env; };                      /* &fn, &mut fn */
struct ferro_fn7    { int64_t (*call)(void *, int64_t); void *env; void (*drop)(void *); }; /* fn, mut fn */

struct ferro_env0 { int64_t *f0; };                      /* captures `total` by &mut */
static ferro_unit c0_main(void *ferro_env, ferro_string *_2) { struct ferro_env0 *_1 = ferro_env; ... }
static int64_t f_double_v(void *env, int64_t _1) { (void)env; return f_double(_1); }  /* only if used as a value */
```

- A borrowing literal's captures live in a struct on the caller's stack: no allocation.
- An owning literal allocates its captures once. With no captures, or for a named function, `env` and `drop` are `NULL` and nothing is allocated.
- The first C parameter must really be `void *`. Calling a function that takes `struct env *` through a `void *` pointer type is undefined behaviour, and clang's sanitizer reports it.

### 8.2 FIR

- Each closure becomes one more `FirFn` after the `FnId` ones, with symbol `c<N>_<parent>`. Local 1 is the pointer to its captures.
- New type kind `Env(id)` with a list of capture types. Don't use a tuple: `emit_types` (`types.rs:230-309`) writes a printer and a clone function for every tuple type in the program.
- New `Rvalue::Closure` (owned), `Rvalue::FnRef` (from captures, a named function, or an owned function value), `Callee::Value(Operand)`, and `Callee::Direct(fn, env)` for literals in expanded library methods.
- `FnLowerer::local_map` (`lower.rs:103`) becomes `LocalId -> Place`. A captured variable is `(*_1).i`, or `*(*_1).i` if captured by reference. Two other uses: `lower.rs:355` and `lower/pat.rs:220`.
- **Call-once closures** take their captures *by value*, because `Operand::Move` must be a whole local (`fir.rs:85`, `validate.rs:116`). The body starts by copying each moved capture into a named local and then does `Consume(_1)`, as `take_payload` does (`lower/option.rs:62`). E0301 and drop flags then work without changes.
- `#line` needs nothing: `FnGen` works per `FirFn` from statement spans (`ferro_codegen_c/src/lib.rs:167`). Panics inside closures get their own location.
- E0301 and drop elaboration work per `FirFn` with no new rules.

### 8.3 Keeping debug builds cheap

One C function and one small struct per literal; no copies of callees per closure. Wrappers for named functions only when used as values. Function types get no printer and share one drop line (`if (p->drop) p->drop(p->env)`).

### 8.4 Harder than expected in today's code

1. **Callees are never treated as expressions.** Every pass skips them: `Uses::parts` (`alias.rs:646`), `AliasCheck` (922), `MoveCheck::visit` (`own.rs:616`), `escapes_in` (`own.rs:150`). `call` in sema accepts only a name (`expr.rs:847`) and gives it type `()` (854). `FnLowerer::call` indexes `t.res[&callee]` (`lower.rs:951`) and would crash. Do this as its own first step.
2. **Wildcard cases that silently skip a check.** `alias.rs:1107`, `own.rs:640` (`_ => self.visit(recv)`), and the `matches!` lists at `own.rs:151` and `own.rs:167`. A new method missing from one of these compiles and is unsound. Make them exhaustive first.
3. **Lowering can't create types.** It borrows `Tables` immutably and looks up types sema happened to make (`lower.rs:563`, `vec.rs:195` in sema, `expr.rs:436`). Capture structs and `&T` for captures need a `TyCtx` that lowering can add to. Generics needs the same, so do it there, once.
4. **Library methods have fixed signatures.** `vec_sig` (`ferro_sema/src/vec.rs:193`) and `builtin_enum_method` return concrete types, but `map`'s result type comes from the closure. They need a helper that checks a callback with known parameter types and returns its result type.
5. **`immutable_hint` and `behind_ref_hint`** (`expr.rs:39`, `549`) find parameters by searching `fns`, so they would miss closure parameters.

## 9. Library

**Smallest set worth shipping:**

| Method | Receiver | Callback | Closure may run |
|---|---|---|---|
| `Option.map`, `Result.map` | by value | `(T) -> U` | at most once |
| `Option.and_then`, `Result.and_then` | by value | `(T) -> Option[U]` / `Result[U, E]` | at most once |
| `Option.unwrap_or_else` / `Result.unwrap_or_else` | by value | `() -> T` / `(E) -> T` | at most once |
| `Result.map_err` | by value | `(E) -> F` | at most once |
| `Vec.map` | `&self` | `(elem) -> U` | many times |
| `Vec.filter` | by value | `(elem) -> bool` | many times |
| `Vec.retain` | `&mut self` | `(elem) -> bool` | many times |
| `Vec.sort_by` | `&mut self` | `(elem, elem) -> bool` | many times |

- All take `&mut fn`, which accepts every kind of function. In the "at most once" rows a literal may also move its captures out.
- **`map_err` is added** because `?` never converts errors (E0238). It is what makes `?` usable across error types: `read_file(&p).map_err(fn(e) => AppError.Io(e))?`.
- **`each` is left out.** `for x in &v` does the same, with `break` and `?`.
- **`elem` is `T` if `T` is Copy, else `&T`.** This follows match bindings (spec 2.7) and makes `xs.map(fn(x) => x * 2)`, `xs.map(double)` and `xs.filter(fn(x) => x > 3)` work. With plain `&T` they would need `*x`, and `xs.map(double)` would be E0202. In a generic body, `T` is Copy only if its bounds say so, and the choice is made once, when the body is checked.
- **`filter` takes the vector.** Kept elements move and the rest are dropped, so nothing is cloned behind the user's back. To keep the original: `v.clone().filter(..)`.
- **`sort_by` takes "is `a` before `b`"**, like Go's `sort.Slice`. No `Ordering` type is needed.

**A container in the middle of an update.** No callback can see one. `retain` and `sort_by` borrow the receiver `&mut` for the call, so any use of it in the closure is E0303, and an owned closure can't refer to it at all.

- `sort_by` must be a **merge sort**. Ferro can't stop a comparison from being inconsistent, and a merge sort stays in bounds with any answers. (Checked under ASan with a comparison that gives inconsistent answers.) It is also stable.
- `retain`, `map` and `sort_by` hold half-moved data while the callback runs. That is safe only because panics abort. **If v0.4 lets a goroutine's panic be caught, these need clean-up guards**; add a comment in the code.
- If traits add a user-written `Drop`, then `retain`, `filter` and `clear` run user code mid-update. It still can't reach the vector, for the same E0303 reason.

Lowering: `Option`/`Result` methods are branches, like `lower_unwrap_or` (`lower/option.rs`). `map`, `filter` and `retain` are loops in FIR. `sort_by` is a generated C function per element type.

**v0.4.** `go fn() { ... }` starts a closure that owns its captures and runs once, so it may change them and move them out. A captured reference or `&fn` is E0310, so nothing on the starting stack is shared. The `Send` check then only has to look at capture types (`Rc`). Because function types hide what they captured, a goroutine that captures a `fn` value needs either a `Send` mark on the type or a rule that such values can't cross. That is for v0.4 to decide.

## 10. Attack programs

Each should become a test in `tests/fail` or `tests/run`.

| # | Program | Verdict | Rule |
|---|---|---|---|
| 1 | `v.map(fn(x) { v.push(x); x })` | E0303 | C1: receiver `Shared`, capture `Mut` |
| 2 | `v.retain(fn(x) => v.len() > x)` | E0303 | C1: receiver `Mut`, capture `Shared` |
| 3 | `each(&v, fn(s) { v.clear(); println("{}", s) })` (user-written `each`) | E0303 | C1, for user functions too |
| 4 | Running a closure while it runs (below) | E0303 | C1 + C3: `*f` lent `Mut` twice |
| 5 | Attack 4 with `helper(a: &fn(..), ..)` | E0202 | no conversion from `&mut fn` to `&fn` |
| 6 | `fn steal(a: &mut fn(), b: &mut fn()) { std.mem.swap(a, b) }` | E0202 | a borrowed function isn't a `&mut T` |
| 7 | `fn exchange[T](a: &mut T, b: &mut T) { std.mem.swap(a, b) }`, called with a `&mut fn()` parameter | E0202 | a type argument is never a borrowed function |
| 8 | `fn keep(f: &fn()) { let g = f }`; `Holder{ f: f }`; `f.clone()` | E0310; E0202; E0241 | borrowed functions can't be stored or copied |
| 9 | `fn make(v: &Vec[int]) -> fn() -> int { fn() => v.len() }` | E0310 | an owning closure can't capture a reference |
| 10 | `let refs = names.map(fn(n) => n)` with `names: Vec[String]` | E0310 | a closure can't return a reference |
| 11 | `twice(fn() => name)` with `name: String` | E0311 | a move out of a closure that may run again (double free) |
| 12 | `let f = fn() => v.len()` then `v.push(1)` | E0301 | the owning closure took `v` |
| 13 | `type R struct { f: fn(&mut R) }`, then `r.f(&mut r)` (the body could do `r.f = other`, freeing itself) | E0303 | C2: the callee stays borrowed during the call |
| 14 | `type Bus struct { hs: Vec[fn(&mut Bus)] }`, `for h in &bus.hs { h(&mut bus) }` | E0304 | the loop holds `bus.hs` |
| 15 | `type R struct { go: mut fn(&R) }`: in the closure `r.go(r)`; outside `r.go(&r)` | E0302; E0303 | a `mut fn` behind `&` can't be called; C2 |
| 16 | `a.map(fn(x) => b.map(fn(y) { a.push(y); y }))` | E0303 | C6 |
| 17 | `match &mut o { Some(s) => run(fn() { o = None; println("{}", s) }), None => {} }` | E0304 | C4 |
| 18 | `match b { x if c.map(fn(n) { b = Box.new(n); n }).is_some() => .. }` | E0308 | C4 in a guard |
| 19 | `both(&mut c, &mut c)`; `pair(f, f)` with `f: &mut fn()` | E0303 | C3 |
| 20 | `self.items.map(fn(x) => self.next(x))` with `next(&mut self, ..)` | E0303 | C1: `*self` overlaps `*self.items` |
| 21 | `o.unwrap_or_else(fn() => name)`, then `name` | E0301 | taken whether or not the closure ran |

Must compile, and run clean under ASan:

| # | Program | Checks |
|---|---|---|
| 22 | `self.items.map(fn(x) => x * self.scale)` | different fields don't conflict |
| 23 | `o.unwrap_or_else(fn() => name)` with `o` both `Some` and `None` | `name` freed exactly once |
| 24 | `v.sort_by(fn(a, b) => true)` | no memory error; order not specified |
| 25 | `f(f(1))` with `f: &mut fn(int) -> int` | the callee is borrowed last |
| 26 | `fs.push(fn() => i)` in `for i in 0..3`; `vec[double, fn(x) => x + k]`; a closure owning another closure | copies per iteration, mixed vector, nested drops |

Attack 4 in full:

```ferro
fn outer(f: &mut fn(&mut fn())) {
    helper(f, fn() => f(fn() {}))          // E0303 here
}
fn helper(a: &mut fn(&mut fn()), b: &mut fn()) { a(b) }

fn main() {
    var v = vec["a"]
    outer(fn(again) {
        for s in &v { again(); println("{}", s) }   // `again` runs this closure a second time...
        v.push("b")                                 // ...which reallocates `v` under the first loop
    })
}
```

No type here is recursive and each function looks harmless alone. This is why "a borrowed closure can't refer to itself" is not enough, and why `mut` has to be in the type.

## 11. Error codes

**Two new codes.** Neither is in `web/src/content/docs/docs/17-errors.md`. The generics and traits designs may also want E0241, so settle the number across all three.

| Code | Meaning |
|---|---|
| E0311 | Moving a captured variable out of a closure that can run more than once |
| E0241 | `.clone()` on a type that can't be copied: a function value, or anything holding one |

**Existing codes that widen:**

| Code | New cases |
|---|---|
| E0102 | hints for `\|x\|` and for a named `fn` inside a body |
| E0202 | a function of the wrong type; wrong number of closure parameters; `&mut fn` passed as `&fn` |
| E0203 | wrong number of arguments when calling a function value |
| E0207 | now only builtins, methods of built-in types, and `p.area` without a call |
| E0209 | `break`/`continue` out of a closure |
| E0212 | a method and a function-typed field with the same name |
| E0214 | calling something that isn't a function; calling a local that holds a function is now fine |
| E0225 | remove `o.map(...)` from its examples |
| E0237 | a closure parameter or result type that can't be worked out |
| E0238 | `?` in a closure refers to the closure's result type |
| E0301 | used after an owning closure took it, including Copy variables the closure changes |
| E0302 | a closure that changes a capture where `fn`/`&fn` is wanted; calling a `mut fn` without mutable access |
| E0303, E0304, E0308 | accesses inside closure bodies; the function being called |
| E0310 | storing a borrowed function; an owning closure that captures a reference; a closure that returns one; a borrowing literal that isn't directly an argument |

## 12. Implementation tasks

| # | Task | Files | After |
|---|---|---|---|
| 0a | Make callees ordinary expressions in every pass; make the wildcard cases exhaustive. No behaviour change | `ferro_sema/src/{expr,own,own/alias}.rs`, `ferro_fir/src/lower.rs` | - |
| 0b | Lowering owns a `TyCtx` it can add to (shared with generics) | `ferro_fir/src/lower.rs` | generics' plan |
| 1 | Syntax: literal, `fn`/`mut fn` types, recovery, hints; highlighting on the site | `ferro_syntax/src/{ast,parser,dump}.rs`, `web/` grammar | - |
| 2 | `Fn` and `FnRef` types, where they may appear, E0241 | `ferro_sema/src/{ty,check,own,hints}.rs` | 1 (`ast.rs`) |
| 3 | First end-to-end slice, without closures: named functions as values, calls, conversions, rules C2 and C3 | `ferro_sema/src/{expr,tables,own/alias}.rs`, `ferro_fir/src/{fir,lower,validate,pretty}.rs`, `ferro_borrowck/src/init.rs`, `ferro_codegen_c/src/{lib,types}.rs` | 0a, 2 |
| 4 | Type-checking literals: parameters, result, captures, kind, `return`/`?`/`break` | new `ferro_sema/src/closure.rs`, `{expr,check,tables,option}.rs` | 3 |
| 5 | Ownership: C1, C4-C6, E0310, E0311 | `ferro_sema/src/{own,own/alias}.rs` | 4 |
| 6 | Lowering and C for closures: captures, owned, borrowed, call-once | new `ferro_fir/src/lower/closure.rs`, `lower{,/pat}.rs`, `ferro_codegen_c/src/*`, message in `ferro_borrowck/src/check.rs` | 0b, 4 |
| 7a | `Option`/`Result` methods | `ferro_sema/src/option.rs`, `ferro_fir/src/lower/option.rs` | 5, 6 |
| 7b | `Vec` methods and the merge sort | `ferro_sema/src/vec.rs`, `ferro_fir/src/lower/vec.rs`, `ferro_codegen_c/src/types.rs` | 5, 6 |
| 8 | Attack tests, a docs chapter plus 10, 12, 14 and 17, an example, a sort benchmark against Go and Rust | `tests/`, `web/src/content/docs/docs/`, `examples/`, `bench/` | grows with 3-7 |

- **In parallel:** 0a with 1; 5 with 6, once `ClosureInfo` is fixed at the start of 4; 7a with 7b, which meet only in the `MethodRes` list in `tables.rs`.
- **Don't merge 6 without 5.** Closures that run without the alias rules are unsound.
- **Overlap with generics and traits:** `expr.rs` (`call`, `method_call`), `ty.rs` and `lower.rs`. Land 0a and 0b before the three efforts split.
- **Order with generics:** tasks 0a to 6 need only 0b from generics. In calls to generic functions, literals must be checked *after* the other arguments, so that `T` is known before a parameter of type `T` is.

## 13. Questions for the owner

1. **`fn(x) => x * 2` or `|x| x * 2`?** Both parse cleanly. Recommend `fn`: it matches declarations, types and `go fn() {...}`.
2. **Should a kept closure that changes a number take it over (E0301 on later use), rather than silently changing its own copy?** Recommend yes. It departs slightly from "copies for Copy types".
3. **Should `Vec` callbacks get Copy elements by value and others as `&T`?** Recommend yes, for `xs.map(double)`. The cost is a difference from `for x in &v`, where `x` is `&int`.
4. **Ship owned `mut fn` in v0.2, or only `&mut fn` parameters?** Recommend shipping it. The check is needed for `&mut fn` anyway, and without it a counter closure can't be written.
