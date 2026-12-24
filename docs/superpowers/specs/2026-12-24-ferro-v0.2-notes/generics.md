# User-defined generics for Ferro v0.2 (draft)

> Background for the [v0.2 design spec](../2026-12-24-ferro-v0.2-design.md), written before it. Where the two differ, the spec wins. Line numbers refer to commit 70a1cb4.

Paths are relative to `crates/` unless they start with `web/` or `bench/`.
Examples use today's declaration form with the decided brackets: `type Stack[T] struct { .. }`. See
owner question 1.

Terms: a *template* is a generic definition (`Stack[T]`); an *instance* is one concrete use of it
(`Stack[int]`); *mono* is the new pass that makes instances.

## 0. Summary of decisions

| # | Decision | Reason |
|---|---|---|
| 1 | A type parameter is a new `TyKind::Param(ParamId)`, with globally unique ids | Every pass can treat it as one more opaque type; no index shifting between `impl` and `fn` params |
| 2 | Each ADT instance keeps its own `AdtId`; a cache maps `(template, args)` to it | All existing code that reads `tcx.adt(id)` keeps working |
| 3 | Instances are made on FIR, after borrow checking and drop elaboration | Every check runs once, on the generic body, so each error is reported once and never per use |
| 4 | An unbounded `T` is treated as the most restricted type: not copyable, needs dropping, contents unknown | What passes for that type is safe for every real one |
| 5 | Type arguments are inferred at one call only | Keeps today's "hint" design; no inference variables to track |
| 6 | Explicit form is `f[int](x)`; name resolution, not the parser, tells it from `v[i]` | No parser guesswork, and no program that is valid today changes meaning |
| 7 | A type argument can't be or contain a reference (E0310) | Otherwise generics store references through the back door |
| 8 | Growth without end is an error at the definition | Keeps the rule "no error appears only on instantiation" |
| 9 | `Option`/`Result` interning moves to the new mechanism now; `Vec`/`Box` stay built in | The first is a small change that removes a duplicate mechanism; the second can't be written in Ferro |
| 10 | Only `impl[T] Stack[T]` in v0.2, no `impl Stack[int]` | Method lookup stays a plain table lookup |

## 1. Representation

### Today
- `TyKind` has no parameter (`ferro_sema/src/ty.rs:101-126`). `Adt(AdtId)` carries no arguments.
- `Option[int]` and `Option[String]` are already separate `AdtDef`s, cached by
  `(BuiltinEnum, Vec<Ty>)` (`ty.rs:301`, `ty.rs:376-412`). So Ferro already interns generic
  instances; only two templates exist and they are hard-coded.

### New
```rust
TyKind::Param(ParamId)                    // interned like any other type

struct ParamDef { name: Symbol, span: Span, bounds: Vec<Bound>, copy: bool }
struct AdtTemplate { name, span, params: Vec<ParamId>, kind: AdtKind /* mentions own Params */ }
struct AdtDef { .., generic: Option<(TemplateId, Vec<Ty>)> }

TyCtx {
    params: Vec<ParamDef>,
    templates: Vec<AdtTemplate>,
    instances: HashMap<(TemplateId, Vec<Ty>), Ty>,     // replaces builtin_enums
}
```
- `TyCtx::subst(ty, &map) -> Ty` replaces parameters. Skip it at once for types with no parameter
  (one cached flag per type, `has_param`).
- **Make an instance**: look in the cache, reserve the id, add it to the cache, *then* fill in the
  fields. That order is what makes `type Tree[T] enum { Leaf, Node(l: Box[Tree[T]], x: T) }` end.
- The body of `impl[T] Stack[T]` uses `Stack[T]`, an instance whose argument is a `Param`. It is an
  ordinary `AdtDef`, so field lookup, patterns and lowering work on it as they are.
- **Don't store the display name.** Option/Result render it eagerly (`ty.rs:405`). With user generics
  a type can reuse itself (`type P[T] struct { a: T, b: T }`, `P[P[P[..]]]`), and its printed name
  doubles in length per level. Store base name and arguments; render on demand, cut off long names in messages.

Rejected: `TyKind::Adt(def, args)` with one shared definition. It is what rustc does, but exhaustiveness,
FIR `project_ty` (`ferro_fir/src/fir.rs:287`) and the C type emitter all read field types straight
from `tcx.adt(id)`, and each would need to substitute.

### What each type query says about `Param`

| Query (`ty.rs`) | Unbounded `T` | `T: Copy` |
|---|---|---|
| `is_copy` (579) | false | true |
| `needs_drop` (537) | true | false |
| `contains_ref` (518) | false, guaranteed by the check in section 4 | same |
| `has_empty_value` (597) | false | false |
| `auto_deref` / `strip_refs` (483, 492) | stop | stop |
| `all_ctors` (`exhaust.rs:132`) | `Ctor::Opaque`: only `_` or a name matches | same |

`contains_ref` returns false for every user ADT today (518-532). Fine now, since fields can't hold references,
but it must look at an instance's arguments, or `id(Wrap[&String]..)` would go unseen.

### Side tables
- `FnInfo.generics: Vec<ParamId>`: the `impl`'s parameters, then the function's own (`tables.rs:295`).
- `Tables.type_args: HashMap<ExprId, Vec<Ty>>`, keyed by the call. Only generic calls have an entry.
- `type_by_name` (`check.rs:91`) maps to a type *or* a template; `methods` (`check.rs:93`) is keyed by
  `(template or type, name)`.
- Struct and variant patterns compare types by equality (`pat.rs:163`, `pat.rs:417`). They must
  compare templates and take the arguments from the matched value.

## 2. Where instances are made

### Today's order
parse, typecheck, then per function: moves and reference escapes (`check.rs:557-574`), aliasing; lower
all functions; borrow check (E0301); drop elaboration; validate; C (`ferro_driver/src/lib.rs:101-143`).

### Decision
```
parse > typecheck > moves/aliasing > lower > borrowck > drops > growth check > [mono] > C
        |------------------ generic bodies, once each -------------------|
```
`ferro check` stops before mono.

Mono works from a list starting at `main` and every non-generic function:
- A call to a generic function is the new `Callee::Generic(fn, args)`. For each new `(fn, args)`,
  clone the finished FIR function, map every type in it, and queue the calls it makes.
- Types sit in only a few places in FIR: `LocalDecl.ty`, `ret_ty`, constants, and
  `Cast`/`Aggregate`/`Variant`/`Vec`. Everything else is worked out from those (`fir.rs:287`).
- Remove `Drop`s whose type no longer needs one (`T = int`). `validate.rs:442` rejects them otherwise.
  Leftover drop flags are harmless, and the C compiler removes them.
- A call through a bound (`x.show()`, `T: Show`) is a third callee kind, resolved here. It must use
  the *same* lookup function as the type checker, not a copy of it.
- Run `validate` before mono (parameters allowed) and after (no parameters left).

### Why it is sound
Each check reasons about types only through the queries in section 1, and `Param` gives the strictest answer to each:
- **Moves (E0301)**: `T` is not copyable, so a second use is an error even if every caller uses `int`.
- **Drops**: elaboration places a drop wherever a `T` may be live. For a type that needs one it is
  exactly the drop needed; for one that doesn't, it is removed.
- **Aliasing**: works on paths, and paths can't go inside a `T`. References are never hidden in a `T` (section 4).
- **Lowering**: decides where to dereference by looking at types. It sees `T`, as the checker did,
  so both agree.

### Tested
I built this pass in a scratch copy of the compiler, with a normal struct standing in for `T`. The
test program covers a stack with `?`, a tree, conditional moves, partial moves out of patterns,
assignment through `&mut`, loops, `mem.replace` and the vector methods. I replaced the stand-in with `int`,
`String`, `Box[int]`, `Vec[String]`, `(int, String)`, `()`, `(int, bool)` and `Option[String]`.
All eight pass validation, and run clean under the address and undefined-behaviour sanitizers.
Drops went from 24 to 8 for the types that need none.
Not covered: real `Param` types, inference, and calls through bounds.

### Rejected
- **One set of typed tables per instance, before lowering.** Copies every table and runs lowering,
  borrowck and drops once per instance; E0301 would be found N times.
- **Substituting while lowering.** Unsound as the code stands: lowering re-derives auto-dereferences from
  types (`lower.rs:391-403`, `lower/pat.rs:370-394`). With `T = Box[P]` it would look through the box
  where the checker saw an opaque `T`.
- **One shared body over pointers or dictionaries.** Ruled out by the owner.

## 3. Inference and explicit arguments

### Rule
Type arguments are found at the call and nowhere else. Nothing after the call can influence it.
1. Take explicit arguments, if given.
2. Check, left to right, the arguments that don't need a hint, and match their types against the
   parameter types.
3. If something is still unknown, match the expected type against the return type.
4. Give number literals their type: the known one, or `int` / `f64`.
5. Check the arguments that need a hint (`None`, `Ok(..)`, `Err(..)`, `vec[]`, `Vec.new()`, a bare
   variant name, a generic constructor), now with their hint.
6. Anything unknown is E0237, naming the parameter: ``can't tell what `T` is; write `f[int](..)` ``.

The same routine serves functions, associated functions, methods, struct literals and variants.
Each argument is checked exactly once, so no error doubles.

### Fit with today's code
- `expected: Option<Ty>` is already only a hint (`expr.rs:66`), and `fits` does the real check
  (`check.rs:686`). Pass a hint only if it is fully known: no "partly known" types in v0.2.
- Checking operands out of order for literals has a precedent (`expr.rs:324-331`).
- `struct_lit` takes no expected type today (`expr.rs:656`) and must get one.
- Match through the same conversions as arguments (`expr.rs:958`): for a parameter `&T`, an argument
  `&mut String` gives `T = String`. Don't peel a box when the parameter side is a bare `T`: `&Box[P]` for
  `&T` gives `T = Box[P]`.
- An argument of type `!` says nothing. If it is the only evidence, the call never happens and its
  type is `!`.

### What users will notice
`let s = Stack.new()` then `s.push(1)` is E0237, as `Vec.new()` is today. Write
`let s: Stack[int] = Stack.new()` or `let s = Stack[int].new()`. The owner fixed local-only inference, and
looking ahead would be a larger redesign.

### Explicit syntax
`f[int](x)`, `Stack[int].new()`, `Tree[int].Leaf`, `Stack[int] { items: vec[] }`, `Vec[int].new()`.
Patterns take none; the matched value gives the type. Methods with their own parameters
(`s.map[U](..)`) can only infer them in v0.2.

### `v[i]` or `f[int]`
Today `f[int](3)` already parses, as a call of an index expression, then fails with E0214, because a
callee must be a plain name (`expr.rs:845`). `f[int, bool](3)`, `S[int] { .. }` and `impl[T]` are parse
errors (E0101). So no valid program changes meaning.
- One item in brackets: keep `Index(base, item)` (`parser.rs:1067`).
- Several items: a new `TypeArgs(base, items)` node.
- Items that can only be types (`&T`, `fn(..)`, `dyn X`): a new `ExprKind::Type`.
- `Name[..] {` starts a struct literal where struct literals are allowed. The `no_struct_lit` flag
  (`parser.rs:53`) already protects `if v[i] { .. }`, so no lookahead is needed.
- The checker reads it as type arguments if the base names a function or type and no local variable of
  that name is in scope. When closures make `v[0](x)` legal, this rule still decides.
- Record the resolved function on the callee node, where `own.rs:153` looks for it.

## 4. What a body may do with `T`

| Operation | Unbounded `T` | Needs |
|---|---|---|
| Move, return, drop, put in a field / tuple / `Vec` / `Box` / `Option` | yes | |
| `&x`, `&mut x`, `*r = v`, `std.mem.swap`, `std.mem.replace` | yes | |
| `{:?}` | yes (owner question 2) | |
| Use twice | no, E0301 | `Copy` |
| `x.clone()` | no, E0225 | `Clone` |
| `==`, `!=`, `v.contains(&x)` | no, E0219 | `Eq` |
| `<`, `+`, `-x` | no, E0219 | a bound from the traits design |
| `{}` | no, E0218 | the printing trait |
| `std.mem.take(&mut x)` | no, E0240 | use `replace` |
| Field, index, `match` on contents, `as_int()` | no | |

Each "no" gets the hint ``add a bound: `T: Clone` ``.

Results for users to know:
- `fn first[T](v: &Vec[T]) -> T { v[0] }` is E0306. Without returned references, reading an element out
  needs `T: Clone`, or `Copy`. The docs should open with this example.
- `Eq` today can hold only for numbers, `bool`, `char`, `()` and `String` (`expr.rs:380-388`). Structs have
  no `==`, so `Vec[T]` search is weak until the traits design provides it.
- `Vec[T].clone()` and `Stack[T].clone()` inside a generic body need `T: Clone` too, checked through the type.
- A user type may define its own inherent `clone`, which wins over the built-in (`expr.rs:1137`). In a generic body
  `T: Clone` must choose one and say so. **For the traits design**: use `impl Clone` if present,
  otherwise the built-in copy; an inherent `clone` is not seen through a bound.

### What `T` can be
Any type a struct field can have: numbers, `()`, `String`, structs, tuples, boxes, vectors, other instances.
- **References: no**, not even inside (`&String`, `Option[&String]`): E0310, also when inferred.
  Check it in the reference-escape pass over `type_args`, beside `escapes_in_payload` (`own.rs:243`),
  so that `Some(r)` isn't reported twice.
- **`!`: no**. E0236 if written.
- **Bare `dyn X`: no**; `Box[dyn X]` and `Rc[X]` are fine.
- **Closures**: a closure that captures references must not become a plain `T`. If the closures design wants
  `fn each[F: Fn(int)](f: F)` to accept one, mark `F` "may borrow": `contains_ref(F)` is then true, and `F` can only be
  called and passed on. Note that E0310 is partly a check of written syntax (`own.rs:54`), and
  would have to look at types for this.

Unused parameters on a type are allowed: `type Id[T] struct { n: int }` harms nothing, and Ferro has no variance.

## 5. Details

**Endless instances.** `fn f[T](x: T, n: int) { f(vec[x], n - 1) }` needs `Vec[Vec[..]]` forever.
- Build a graph over type parameters. For each generic call, draw an edge from each caller parameter
  used in an argument to the parameter it fills. Mark the edge *growing* if the argument wraps the
  parameter (`Vec[T]`) rather than being it (`T`).
- A cycle with a growing edge is E0242, at the definition, even if the function is never called.
- Same rule for types: `type D[T] struct { x: Option[Box[D[Vec[T]]]] }`.
- Allowed: `f[T]` calling `f[int]`; two functions calling each other with the same `T`.
- Calls through bounds hide which `impl` runs. Track which written types can reach each bounded
  parameter and follow the matching impls. This never misses endless growth, but may in rare
  cases refuse a program that would have ended. It also looks at the whole program: a new call can
  complete a cycle, and the error goes on the call that does.
- Keep a high internal limit as a safety net for compiler bugs, not as a language rule.

**Recursive types without a box (E0229).** `contains_adt` compares `AdtId`s and stops on repeats
(`check.rs:364`). With generics it must compare templates, or `type D[T] struct { x: Option[D[String]] }` slips through.
It must also look through arguments: `type A struct { x: Wrap[A] }`. Check templates before
filling in any instance, or the expansion itself won't end.

**Exhaustiveness** runs once on the generic body, with `T` opaque. Only a wildcard or name covers a `T`,
so a match that is exhaustive there is exhaustive for every instance.

**C names.** Today: `f_<name>` and `m<adt>_<name>` (`lower.rs:146-149`). Instances: `g<N>_<name>`, with a comment
`/* first[String] */` above. A counter is short and can't collide; give numbers in worklist order so output is stable.

**`{:?}`** prints `Stack { .. }`, not `Stack[int] { .. }`, as Rust does. Codegen uses `def.name`
(`codegen_c/src/types.rs:660`), so it must take the base name.

**`#line` and panics** come from spans, which cloning keeps. All instances report the generic source line. Add the instance
name to panics only if users ask.

**Codegen emits glue for every interned type** (`codegen_c/src/types.rs:115` walks `tcx.all()`). It must skip types that mention
a parameter; better, emit only types reachable from emitted functions.

## 6. Option, Result, Vec, Box

| Type | Now | Cost | Why |
|---|---|---|---|
| `Option`, `Result` | Move the *type* side: two predeclared templates, constructors through section 3 inference | Small: replace `ty.rs:301`, `ty.rs:354-412`; adapt `option.rs:21` | One cache and one inference routine, tested by all existing Option tests |
| Their methods, `?`, messages | Stay special; keep the `builtin` tag | none | Good messages now; the methods need multi-file spans and a prelude to move |
| `Vec`, `Box` | Stay `TyKind`s | none | Need raw memory, which Ferro can't express; `Box` also has special deref and move rules |

Later: write Option/Result methods in a Ferro prelude, once modules exist.

## 7. Compile speed

Measured on the 50,124-line benchmark (3,369 functions, release build, WSL2, 8 cores, one run except the first row):

| Step | Total | Per function |
|---|---|---|
| Clone and map FIR (prototype, 6 runs) | 47-59 ms | about 0.015 ms |
| C generation | 379 ms | 0.11 ms |
| `cc`, unoptimized | 23,173 ms | 6.9 ms |

- An instance costs its C text and the C compiler's time; mono itself is noise. `tcc`, the default when
  installed, will be much cheaper than `cc`; I didn't measure it.
- A program with no generics pays for one flag check. Keep the 50k benchmark within noise, and add a generic
  module to `bench/gen.py`.
- `needs_drop` walks the type each time (`ty.rs:537`); cache it, since mono calls it more.
- `struct_lit` clones the whole `AdtDef` (`expr.rs:679`); worth fixing when it is edited.
- Merging instances that have the same layout is a later option.

## 8. Attacks

Assume `type Pair[T] struct { a: T, b: T }`, `fn id[T](x: T) -> T { x }`, and `r: &String`. All rejected cases must fail
even if the function is never called.

```
// 1. E0310: a reference stored by inference
fn keep[T](v: &mut Vec[T], x: T) { v.push(x) }
fn hold[T](x: T) { var v = Vec[T].new(); keep(&mut v, x) }   // fine by itself
fn bad(r: &String) { hold(r) }
// 2. E0310: a reference returned / explicit form
fn bad(r: &String) -> int { id(r).len() }
fn bad(r: &String) -> int { id[&String](r).len() }
// 3. E0310: a reference hidden one level down
fn bad(r: &String) { id(Some(r)) }                        // one error, not two
fn bad(r: &String) { let p = Pair { a: r, b: r } }
// 4. E0301: double free, at the definition, although only used with int
fn dup[T](x: T) -> (T, T) { (x, x) }
fn main() { dup(1) }
// 5. E0306: element moved out from behind a reference
fn first[T](v: &Vec[T]) -> T { v[0] }
// 6. E0305: move out through a reference
fn steal[T](r: &T) -> T { *r }
// 7. E0303: two mutable borrows of one value
fn swap2[T](a: &mut T, b: &mut T) { std.mem.swap(a, b) }
fn main() { var x = "a"; swap2(&mut x, &mut x) }          // also (&mut v[0], &mut v[1])
// 8. E0304: push while iterating
fn grow[T: Clone](v: &mut Vec[T]) { for x in &*v { v.push(x.clone()) } }
// 9. E0310: returning a reference
impl[T] Stack[T] { fn peek(&self) -> &T { &self.items[0] } }
// 10. E0202: instances mixed up
fn f(a: Pair[int]) {}    fn main() { f(Pair { a: "x", b: "y" }) }
// 11. E0241: false claim of Copy
fn dup2[T: Copy](x: T) -> (T, T) { (x, x) }    fn main() { dup2("s") }
// 12. E0242: endless instances; endless type
fn f[T](x: T) { f(vec[x]) }
type D[T] struct { x: Option[Box[D[Vec[T]]]] }
// 13. E0229: infinite size through an instance
type W[T] struct { x: T }    type A struct { x: W[A] }
// 14. E0240: `take` leaves a hole
fn t[T](r: &mut T) -> T { std.mem.take(r) }
// 15. E0401: missing case, would read the wrong union member
fn g[T](t: Tree[T]) -> T { match t { Node(_, x, _) => x } }
```
Must be **accepted** and sanitizer-clean for `T` = `int`, `()`, `String`, `Box[int]`, `Vec[String]`:
```
// 16. old value dropped exactly once
fn set[T](r: &mut T, v: T) { *r = v }
// 17. b dropped, a not
fn fst[T](p: Pair[T]) -> T { match p { Pair { a, .. } => a } }
// 18. dropped on one path only
fn maybe[T](c: bool, a: T) { if c { eat(a) } }
// 19. T = Box[int] must clone the box, not the int behind it
fn copy[T: Clone](r: &T) -> T { r.clone() }
```
I ran attacks 4 to 9, 14 and 15 on today's compiler with a plain struct in place of `T`; each gives the code shown.
16 to 19 ran clean in the prototype. The others (1 to 3 and 10 to 13) need generics to exist and are untested; today `Some(r)`
and `Box.new(r)` do give E0310.

## 9. Error codes

Checked against `web/src/content/docs/docs/17-errors.md`. E0241 is the first free code after the last in use. The gaps E0220, E0222, E0227
and E0309 are undocumented; leave them. Agree on ranges with the traits and closures designs.

| New | Meaning |
|---|---|
| E0241 | A type argument doesn't satisfy a bound. Shows the call and the bound |
| E0242 | A function or type that would need endlessly many instances |
| E0243 | A generic `impl` header that isn't exactly the type's own parameters (`impl Stack[int]`, `impl[T, U] Stack[T]`) |

| Extended | New case |
|---|---|
| E0211 | `main` with type parameters |
| E0212 | A repeated type parameter, or one named like a type |
| E0218, E0219, E0225, E0240 | Printing, operator, method or `take` on a `T` without the bound |
| E0229 | Infinite size through a type argument |
| E0236 | Wrong number of arguments, on functions too; a type parameter given arguments; `!` as an argument |
| E0237 | Can't infer a type parameter |
| E0310 | A type argument that is or contains a reference |

## 10. Tasks

| # | Task | Files | Needs |
|---|---|---|---|
| 1 | Syntax: parameters, bounds, type arguments | `ferro_syntax/src/{ast,parser}.rs`, AST dump | |
| 2 | Types: `Param`, templates, cache, `subst`, queries; Option/Result onto templates; E0229, E0242 for types | `ferro_sema/src/{ty,exhaust}.rs`, `codegen_c/src/types.rs` (match arms) | |
| 3 | Generic items, scopes, method table, patterns | `ferro_sema/src/{check,tables,hints,pat}.rs` | 1, 2 |
| 4 | Inference and explicit arguments | new `ferro_sema/src/infer.rs`; `expr.rs`, `option.rs`, `vec.rs` | 3 |
| 5 | References as type arguments; attack tests | `ferro_sema/src/own.rs`, `tests/fail` | 4 |
| 6 | Generic callees in FIR, lowering, validation | `ferro_fir/src/{fir,lower,pretty,validate}.rs`, `lower/*` | 2 |
| 7 | Mono pass and growth check for functions | new `ferro_fir/src/mono.rs`; `ferro_driver/src/lib.rs` | 2, callee type from 6 |
| 8 | Codegen: names, reachable types only, base names in `{:?}` | `codegen_c/src/{lib,types}.rs` | 2 |
| 9 | Run tests under sanitizers, docs chapter, error page, highlighting, benchmark | `tests/run`, `web/src/content/docs/docs/`, `web/src/syntax/ferro.tmLanguage.json`, `web/src/lib/ferro-code.ts`, `bench/gen.py` | 4, 7, 8 |

- In parallel: 1 with 2; then 6, 7 and 8 beside 3, 4 and 5. Agree on `type_args` and `Callee::Generic` first.
- Traits, closures and `Rc` all add to `TyKind` and `ferro_sema/src/ty.rs`. Land task 2 before those start.
- Task 4 rewrites the call code in `expr.rs`, which closures also need: do them one after the other.
- Task 7 can be tested before 3 and 4 work, with hand-built FIR.

## 11. Questions for the owner

1. **Declaration syntax.** The decided `struct Stack[T] { .. }` isn't today's form, which is `type Stack struct { .. }`
   (`parser.rs:248`). Recommend `type Stack[T] struct { .. }`: consistent, and breaks nothing. Switching to `struct Name` means changing every
   existing program and all docs, and is a separate decision.
2. **`{:?}` on every `T`?** Recommend yes: it works on every type today and debugging stays easy. The price: closures
   and `dyn` values must print something, such as `<fn>`.
3. **`.clone()` needs `T: Clone`?** Today every type has `.clone()`, so it could be allowed on every `T`. Recommend requiring the
   bound: copying cost shows in the signature, and types that must not be cloned stay possible.
4. **`impl Stack[int] { .. }`?** Recommend not in v0.2; it can be added without breaking code.
5. **Rare refusals in the growth check through bounds** (section 5)? The alternative is a depth limit, whose error appears only on
   instantiation, against your rule. Recommend the check.
