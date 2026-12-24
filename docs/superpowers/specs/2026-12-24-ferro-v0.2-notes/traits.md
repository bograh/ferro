# Traits, `dyn Trait` and `Rc[T]` for Ferro v0.2: design draft

> Background for the [v0.2 design spec](../2026-12-24-ferro-v0.2-design.md), written before it. Where the two differ, the spec wins. Line numbers refer to commit 70a1cb4.

Input to the v0.2 spec. File references are to `main` at 70a1cb4; `sema/`, `fir/`, `borrowck/` and `codegen/` stand for `crates/ferro_sema/src/`, `crates/ferro_fir/src/`, `crates/ferro_borrowck/src/` and `crates/ferro_codegen_c/src/`.

"Tested" means I ran it. Everything else comes from reading the code.

---

## 0. Summary

- A trait holds required methods, default methods and associated functions. Nothing else in v0.2.
- Seven built-in traits: `Clone`, `Eq`, `Ord`, `Hash`, `Display`, `Copy` and `Drop`. `{:?}` stays built in and works on every type.
- Every type is `Clone` automatically, except types with a `Drop` impl, function values, `Box[dyn T]`, and types that contain one of these. `Eq`, `Ord` and `Hash` are opted into with an empty impl: `impl Eq for Point {}`.
- An impl is found by its trait and the outermost type constructor. Each such pair has at most one impl, so there is no overlap to check. Blanket impls are out.
- `dyn Trait` is a data pointer plus a table pointer. It appears only behind `Box`, `Rc`, `&` and `&mut`.
- `Rc[T]` is a pointer to the value, with the count stored just before it. In the checker it behaves like a box that is always behind a `&`.
- The central safety argument: Ferro has no globals, no interior mutability and no stored references, so user code called from inside a built-in operation can reach only the values it was handed. The attack programs in section 8 test this. **It stops being true when `Mutex` (v0.4) or any RefCell-like type arrives**, and the generated functions must be reviewed again then.

---

## 1. What a trait may contain

```ferro
trait Shape {
    fn area(&self) -> f64                       // required
    fn describe(&self) -> String { "a shape" }  // default
    fn unit() -> Self                           // associated function
}

impl Shape for Circle {
    fn area(&self) -> f64 { 3.14159 * self.r * self.r }
    fn unit() -> Self { Circle { r: 1.0 } }
}
```

| Feature | v0.2 | Reason |
|---|---|---|
| Required methods (`self`, `&self`, `&mut self`) | In | The point of the feature |
| Default methods | In | Checked as a generic body whose type parameter is `Self`, bounded by the trait. That is machinery generics need anyway |
| `Self` in signatures | In | `eq(&self, other: &Self)` needs it. `resolve_type` already has a `Self` slot (`sema/check.rs:137`) |
| Associated functions (`T.unit()`) | In | Same lookup as a method; `type_name_expr` (`sema/expr.rs:1079`) only has to find type parameters too |
| Supertraits | Out | `[T: A + B]` covers generic code. They add bound expansion, cycle checks and nested tables |
| Generic traits (`trait Into[T]`) | Out | They break "one impl per trait and type constructor" |
| Associated types | Out | Only iterators need them, and those are not in v0.2 |
| Generic methods inside a trait | Out | They can't go in a `dyn` table and complicate comparing signatures. Methods with their own type parameters stay allowed in inherent impls (generics design) |
| Associated constants | Out | Ferro has no constants |

The parser recognises each "out" form and reports E0272 ("not supported yet"), so nobody gets a confusing E0101.

**An impl method must match the trait exactly** after replacing `Self`: receiver kind, parameter types, return type (E0263). Parameter names may differ. Exact matching keeps generic calls and `dyn` tables simple.

**`trait` and `dyn` are contextual, not keywords.** `fn trait(dyn: int)` compiles today (tested) and must keep compiling. `trait Name` at the start of an item and `dyn Name` in a type are both syntax errors in v0.1, so treating them specially there breaks nothing.

---

## 2. Built-in traits

### 2.1 The set

```ferro
trait Clone   { fn clone(&self) -> Self }
trait Eq      { fn eq(&self, other: &Self) -> bool }
trait Ord     { fn cmp(&self, other: &Self) -> Ordering }
trait Hash    { fn hash(&self) -> uint }
trait Display { fn to_string(&self) -> String }
trait Drop    { fn drop(&mut self) }
trait Copy    {}          // a bound only; programs can't implement it

type Ordering enum { Less, Equal, Greater }
```

| Trait | Implemented by | User types get it by | Connects to |
|---|---|---|---|
| `Clone` | Every type without a `Drop` impl, a function value or a `Box[dyn T]` in it | Automatically; or a written impl | `.clone()`, and the parts of a built-in clone |
| `Eq` | Scalars, `()`, `String`; tuples, `Vec`, `Option`, `Result`, `Box`, `Rc` of `Eq` | `impl Eq for P {}`, or a written `eq` | `==`, `!=`, `Vec.contains` |
| `Ord` | As `Eq`, without `()` | `impl Ord for P {}`, or a written `cmp` | `<`, `<=`, `>`, `>=` |
| `Hash` | As `Eq`, **without floats** | `impl Hash for P {}`, or a written `hash` | Nothing built in; used by the map |
| `Display` | Numbers, `bool`, `char`, `String`; `Box`, `Rc` and references of those | A written `to_string` only | `{}` |
| `Copy` | Exactly what `is_copy` says (`sema/ty.rs:579`) | Not possible in v0.2 | Bound `[T: Copy]` |
| `Drop` | Nothing | A written `drop` only | Drops |

**The empty impl means "the built-in version".** `Clone`, `Eq`, `Ord` and `Hash` have a built-in, field-by-field version. Leaving the method out of the impl selects it, and every field must implement the trait (E0241 names the first that doesn't). This needs no new syntax, and the opt-in stays visible in the source. For generic types the bounds are written out: `impl[A: Eq, B: Eq] Eq for Pair[A, B] {}`.

Structural order: fields in declaration order; variants by position, then their fields; vectors like dictionary words; strings by bytes, which for UTF-8 is the same as by character.

### 2.2 Decisions, one by one

- **No `Debug` trait.** `{:?}` works on every type today and keeps doing so, including on a `T` without bounds and on `dyn`. A trait would add a bound to nearly every generic function for no gain.
- **No `Default`.** `std.mem.take` already covers the types with an empty value (`sema/ty.rs:597`), and programs can write their own trait with an associated function.
- **One `Eq`, one `Ord`, floats included.** Today's `==` and `<` work on floats, and a generic `max` should take them. On floats, `==` and `<` keep their usual meaning, also in generic code. `cmp` must give an answer for NaN, so it puts NaN before every number, as Go's `cmp.Compare` does.
- **No `Hash` on floats.** Then a float can't be a map key, and `NaN != NaN` can't lose entries.
- **`hash` returns a `uint`**, with no hasher object. To combine fields by hand, hash a tuple: `(self.x, self.name.hash()).hash()`. This matters because hash arithmetic written in Ferro panics in debug builds: `h * 1099511628211` hits "attempt to multiply with overflow" (tested). The built-in versions run in C, where unsigned arithmetic wraps.
- **Hash values are the same on every run.** Tests stay repeatable. The docs should warn that crafted keys can make a map slow.
- **`Display` returns a `String`.** One method, no writer type, and `42.to_string()` comes for free. The cost is one short-lived string per printed user value.
- **A `format("...", args)` built-in must come with `Display`.** Without it nobody can write a useful `to_string`: v0.1 has no way to turn an `int` into a `String`.
- **`[T: Clone]` (or `[T: Copy]`, which includes it) is required to call `.clone()` on a `T`.** Types with `Drop` make this a real condition. Generics proposes the same.
- **Type names give way to the program's own.** `type Rc struct`, `type Ordering enum` and `type Eq struct` compile today (tested). The new names must not join `is_builtin_type_name` (`sema/check.rs:692`), which reports E0212. They act like `read_line`: a declaration in the program wins. Declaring a *trait* with a built-in trait's name is E0212, since no v0.1 program can contain one.
- **`Ordering` is made on first use and hidden from two searches over all enums**: `sema/pat.rs:87`, which rejects a binding named like any enum's variant, and `variant_hint` (`sema/expr.rs:977`). `match e { Less => 1 }` binds a variable today (tested) and must keep doing so.

### 2.3 Operators on user types

`a == b` on a type that isn't Copy borrows both operands where they are. `borrowed_operands` (`fir/lower.rs:555`) and the alias check in `binary` (`sema/own/alias.rs:1120`) already do this for strings, and both decide by "not Copy" rather than "is String". So user types and type parameters get the right move and alias rules without new checks. What changes:

- `operator_applies` (`sema/expr.rs:369`) asks the trait solver for `Eq` and `Ord`.
- `intern_string_ref` (`sema/expr.rs:436`) must intern `&T` for any borrowed operand type.
- Codegen: `eq_expr` (`codegen/types.rs:190`) becomes a call to a generated `ferro_eq_<type>`; `ferro_cmp_<type>` and `ferro_hash_<type>` are its siblings.
- Both operands still need the same type: with `r: &P`, write `*r == p`, as for strings today.

Arithmetic operators stay built in; there is no `Add` trait. A generic `sum` over numbers is therefore not possible in v0.2.

### 2.4 Clone: keeping the chapter 10 promise

Chapter 10 says the built-in copy "will use a type's own `clone` for its parts". The rule:

1. `x.clone()` calls the type's **inherent** `clone` if it has one, with any signature, as today. `fn clone(&self) -> int` compiles in v0.1 (tested).
2. Otherwise it is `Clone.clone`: the written impl if there is one, else the built-in copy.
3. The built-in copy clones each part by rule 2 only. An inherent `clone` is never used for parts, because its signature isn't known to fit and because v0.1 programs would change behaviour. Use `impl Clone for T` to get that.

So the documented example keeps printing what it does now, and changes only once the author writes `impl Clone for Counter`.

**A trap in the current code.** `owned_parts` keeps only fields that need dropping (`codegen/types.rs:461`), and everything else is copied bitwise. A struct with only an `int` and a user `Clone` needs no drop, so its `clone` would be skipped inside other values. Clone glue needs its own question, "is a bitwise copy a correct clone?", which is false when a drop is needed *or* a user `Clone` is inside.

**Types with `Drop` lose the automatic clone.** Copying a file handle's number would close the file twice. `impl Clone for File {}` brings the built-in copy back; a written `clone` can do something better. No v0.1 program is affected.

### 2.5 User-defined `Drop`: in, with tight rules

```ferro
impl Drop for Guard {
    fn drop(&mut self) { println("leaving {}", self.name) }
}
```

- **When:** wherever the value is dropped today. `drop` runs first, then the fields are dropped in declaration order.
- **Who:** only the program's structs and enums. For a generic type the impl covers every instance with the type's own bounds and nothing more (E0271); otherwise whether a value is cleaned up would depend on its type argument.
- **No direct calls:** `x.drop()`, `Drop.drop(&mut x)`, `[T: Drop]` and `dyn Drop` are E0270. To drop early, move the value: `fn done[T](x: T) {}`. An inherent method that happens to be called `drop` stays an ordinary method.
- **Moves out of fields:** already impossible with `s.f` (E0306). Patterns are the one way to take a value apart, so a pattern that moves something out of a type with `Drop` is the new **E0312**. Patterns that only copy or borrow are fine, and so is `std.mem.take(&mut self.items)` inside `drop`. The check walks the pattern from the root to each moving binding (`moving_binding`, `sema/tables.rs:358`) and looks at every type on the way, so a guard inside a tuple is caught too.
- **Panics:** a panic exits at once and drops nothing (`ferro_panic` calls `_Exit`). A `drop` that panics ends the program. Without unwinding there is no "panic while dropping" problem. The docs must say `drop` is not a guarantee.
- **Timing becomes visible.** v0.1 already defines it, and I would keep it: `let _ = make()` drops at the end of the statement, and `let _ = x` drops nothing. One rule differs from Rust: parts matched by `_` or `..` in a *moving* pattern are dropped as the arm starts (`take`, `fir/lower/pat.rs:86`). It is already in chapter 10.
- **`needs_drop` must return true for a type with a `Drop` impl even when no field needs it** (`sema/ty.rs:544`). It must know the impls before the first call.

---

## 3. The finish line: a hash map written in Ferro

Declarations are `type Name struct`, so the task's `struct HashMap[...]` is written as below.

```ferro
type Entry[K, V] struct {
    hash: uint
    key: K
    value: V
}

type HashMap[K: Hash + Eq, V] struct {
    buckets: Vec[Vec[Entry[K, V]]]
    len: int
}

impl[K: Hash + Eq, V] HashMap[K, V] {
    fn new() -> Self { Self { buckets: Vec.new(), len: 0 } }
    fn len(&self) -> int { self.len }
    fn is_empty(&self) -> bool { self.len == 0 }

    fn slot(&self, hash: uint) -> int {
        (hash % self.buckets.len().as_uint()).as_int()
    }

    // Where `key` is: its bucket and its index there.
    fn position(&self, hash: uint, key: &K) -> Option[(int, int)] {
        if self.buckets.is_empty() { return None }
        let b = self.slot(hash)
        for i in 0..self.buckets[b].len() {
            if self.buckets[b][i].hash == hash && self.buckets[b][i].key == *key {
                return Some((b, i))
            }
        }
        None
    }

    fn grow(&mut self) {
        let count = if self.buckets.is_empty() { 8 } else { self.buckets.len() * 2 }
        var old = std.mem.take(&mut self.buckets)
        for _ in 0..count { self.buckets.push(Vec.new()) }
        while let Some(bucket) = old.pop() {
            var entries = bucket
            while let Some(e) = entries.pop() {
                let b = self.slot(e.hash)
                self.buckets[b].push(e)
            }
        }
    }

    // Returns the value that was there before, if any.
    fn insert(&mut self, key: K, value: V) -> Option[V] {
        let hash = key.hash()
        if let Some((b, i)) = self.position(hash, &key) {
            return Some(std.mem.replace(&mut self.buckets[b][i].value, value))
        }
        if self.len >= self.buckets.len() { self.grow() }
        let b = self.slot(hash)
        self.buckets[b].push(Entry { hash, key, value })
        self.len += 1
        None
    }

    fn remove(&mut self, key: &K) -> Option[V] {
        let (b, i) = self.position(key.hash(), key)?
        self.len -= 1
        let last = self.buckets[b].len() - 1
        self.buckets[b].swap(i, last)
        let Entry { value, .. } = self.buckets[b].remove(last)
        Some(value)
    }

    fn contains_key(&self, key: &K) -> bool {
        self.position(key.hash(), key).is_some()
    }

    // Moves every entry out, in no particular order.
    fn into_entries(self) -> Vec[(K, V)] {
        var HashMap { buckets, .. } = self
        var out: Vec[(K, V)] = Vec.new()
        while let Some(bucket) = buckets.pop() {
            var entries = bucket
            while let Some(Entry { key, value, .. }) = entries.pop() {
                out.push((key, value))
            }
        }
        out
    }
}

// `get` can't return a reference, so it returns a copy.
impl[K: Hash + Eq, V: Clone] HashMap[K, V] {
    fn get(&self, key: &K) -> Option[V] {
        let (b, i) = self.position(key.hash(), key)?
        Some(self.buckets[b][i].value.clone())
    }
}
```

In `wordfreq.fe`, `count` and `find` go away:

```ferro
var counts: HashMap[String, int] = HashMap.new()
...
let n = counts.get(&word).unwrap_or(0)
counts.insert(word, n + 1);
...
var entries = counts.into_entries()
sort(&mut entries)
```

**Tested:** the same code with `K = String` and `V = int` filled in by hand, and a hash function in place of `Hash`, compiles with today's compiler and runs correctly in debug and release builds (1,004 distinct keys, with growth, removal, `keys` and `into_entries`). So the move and alias rules already allow this design. Nothing about ownership has to change; only the generic layer is missing.

**What it needs**

| Need | From |
|---|---|
| Generic structs with bounds; generic impls; `Self` as a generic type | Generics |
| Several impl blocks for one type with different bounds | Generics (v0.1 already allows several blocks) |
| `HashMap.new()` taking its type arguments from the annotation | Generics |
| `Entry { hash, key, value }` inferring its type arguments; generic struct patterns | Generics |
| `key.hash()` on `K`; `==` on places of type `K` | Traits |
| `Hash` and `Eq` for `String` and `int` | Traits |
| `V: Clone`, with `.clone()` on a place of type `V` | Traits |
| `Option[(int, int)]`, `Vec[Vec[Entry[K, V]]]` as instances inside a generic body | Generics |
| Bounds on `type HashMap[K: ...]` checked wherever the type is named | Both |

It doesn't need `Rc`, `dyn`, `Drop`, `Ord`, `Display` or closures.

**Living without returned references.** `get` copies and `insert` returns the old value. With closures, a later method avoids both the copy and the second lookup: `counts.update(word, 0, fn(n) => *n += 1)`, where the parameter's type is `&mut fn(&mut V)`. The closures design has to allow a `&mut V` parameter there. A map whose values aren't `Clone` can hold `Rc[V]`; then `get` shares the value cheaply.

---

## 4. Finding a method

For `x.m(args)`, strip references from the type of `x`, then try each type on the way in: `Rc[Box[P]]`, then `Box[P]`, then `P`. At each type:

1. inherent methods: the program's, or the built-in ones for `String`, `Vec`, `Option`, `Result`;
2. methods of traits that have an impl for that type constructor.

The first type with a match wins. If two traits match at the same type, that is E0267, with the hint to write `Show.show(&x)`.

- **Inherent wins over traits**, as in Rust. Every v0.1 call keeps its meaning.
- **Outer types first** generalises what `clone` on a box does as a special case today (`clones_box`, `sema/expr.rs:1136`): `b.clone()` clones the box, and `rc.clone()` shares.
- **The type constructor decides, then bounds are checked.** If `Vec[T]` has an impl of `Show` that needs `T: Show`, then `v.show()` on a `Vec[File]` is E0241 about `File`. It doesn't go on searching.
- **On a type parameter `T`**, only the methods of its bounds exist. Two bounds with the same method name are E0267 at the call. Calling a method that some trait has but `T` lacks a bound for is E0225, with the hint `T: Show`.
- **`Trait.method(x, args)`** calls a trait's method by name; the receiver is an ordinary first argument (`Shape.area(&c)`). It parses today as a method call on a name, like `Point.new()`.
- **`T.f()` and `Point.f()`** find associated functions the same way: inherent first, then traits.

**Impls for built-in types.** `impl Show for int`, `for String`, `for Vec[T]` and so on are allowed for the program's own traits. `impl int { ... }` stays E0230, with a new hint to define a trait. The target of an impl can no longer be a bare name (`ImplDecl.ty` is an `Ident`, `ast.rs`), and the `methods` map can no longer be keyed by an exact `Ty` (`sema/check.rs:93`); it needs the type constructor.

**Hazard: catch-all match arms.** `MethodRes` gets new variants (trait method, qualified call, `dyn` call, `Rc` functions). Three places have a catch-all that would quietly accept them and skip a safety check:

- `sema/own/alias.rs:1107`, `_ => return`: no E0303 for the call;
- `sema/own.rs:640`, `_ => self.visit(*recv)`: a by-value `self` wouldn't count as a move;
- `sema/own.rs:168`, a `matches!` list: `&x` arguments would be rejected.

The first task should replace all three with exhaustive matches.

---

## 5. Coherence

**An impl is identified by (trait, type constructor), and each pair has at most one impl (E0265).** The constructors are each scalar type, `String`, `Vec`, `Box`, `Rc`, `Option`, `Result`, tuples of each length, and each struct or enum.

- The target's type arguments must be distinct type parameters: `impl[T: Show] Show for Vec[T]`. `impl Show for Vec[int]` is E0266, with the hint to wrap the vector in a struct. With this rule two impls overlap exactly when their constructors are equal, so a map lookup is the whole check.
- `impl[A, B] Show for (A, B)` is fine. `impl[T] Show for (T, T)` is E0266.
- **No blanket impls** (`impl[T: Show] Describe for T`, E0266). They overlap with everything, and they could make the search for an impl run forever.
- **No impls on references or on `dyn` types** (E0266).
- **A built-in trait on a built-in type is E0266**, even where it is missing, such as `impl Display for Vec[T]`. This is the rule packages will need in v0.3: an impl belongs in the package that defines the trait or the type. In v0.2 everything the program declares is one package and the built-ins are another, so no v0.2 program will break.

**The search always ends.** To answer "does `X` implement `Trait`?", find the one impl, substitute, and ask again for its type arguments, which are smaller types. Automatic `Clone` walks fields and can meet the same type again (`List` holds `Option[Box[List]]`). A type already being looked at counts as "yes", which is how `needs_drop_inner` handles it (`sema/ty.rs:544`).

---

## 6. `dyn Trait`

### 6.1 Where it may appear

`Box[dyn Shape]`, `Rc[dyn Shape]`, `&dyn Shape` and `&mut dyn Shape`. Anywhere else is E0269: its size isn't known. A type parameter can never stand for a `dyn` type. A bare `Shape` used as a type is E0260, with the hint `&dyn Shape`.

Only one trait: `dyn A + B` is E0272. Keep that syntax free, because v0.4 will need `dyn Shape + Send`.

### 6.2 Which traits qualify (E0268)

Every method must take `&self` or `&mut self`, must not mention `Self` elsewhere, and the trait must have no associated functions. The rule applies to the whole trait. Rust's per-method escape (`where Self: Sized`) isn't worth its syntax here.

Of the built-ins, `Display` and `Hash` qualify. `Clone`, `Eq` and `Ord` don't, and `Copy` and `Drop` are excluded.

### 6.3 Conversion

`Box[Circle]` becomes `Box[dyn Shape]`, and `Rc` likewise, **wherever an expression has that expected type**: annotations, arguments, fields, returns, assignments, elements of a typed `vec[...]`, variant payloads and branches. The place for this is `expr_with` (`sema/expr.rs:66`), which sees every expression with its expected type. Then both branches of an `if` convert on their own before `join` compares them.

`&Circle` becomes `&dyn Shape` only as a call argument, next to the existing `ref_coercion` (`sema/expr.rs:958`). `&Box[dyn Shape]` to `&dyn Shape` already follows from the box step there.

Record the conversion in a side table and **keep `expr_ty` as the type before conversion**, as `coercions` does now. The move and alias checks read `expr_ty`, and converting a box moves it.

Containers don't convert: `Vec[Box[Circle]]` to `Vec[Box[dyn Shape]]` is E0202. Nothing converts back to the concrete type, and nothing converts one `dyn` into another.

### 6.4 Layout in C

```c
typedef struct ferro_vt3 ferro_vt3;             /* one per trait */
typedef struct { void *data; const ferro_vt3 *vt; } ferro_dyn3;

struct ferro_vt3 {
    void (*drop)(void *);                       /* the value, not its memory */
    void (*debug)(FILE *, const void *);
    double (*m0_area)(void *);                  /* methods in trait order */
};

static double ferro_th5_3_area(void *p) { return m5_t3_area(p); }  /* thunk */
static const ferro_vt3 ferro_vt3_for5 = { ... };   /* one per trait and type */
```

`Box[dyn T]`, `Rc[dyn T]`, `&dyn T` and `&mut dyn T` are all this one struct, passed by value.

- **The table must hold small wrapper functions, not casts of the real ones.** I built both. Clang's `-fsanitize=undefined` reports "call to function through pointer to incorrect function type" for the cast version, and the project's own test routine runs `CC=clang`. GCC says nothing. The wrappers pass both.
- **A `dyn` place has no C value.** `(*b)` can't be written for `b: Box[dyn T]`. `Rvalue::Ref` of a place ending in such a deref must emit the pair under the deref (`codegen/lib.rs:246`, `:310`).
- **Generated functions must skip `dyn`.** `emit_types` makes `ferro_new_` and `ferro_unbox_` for every box type in the program (`codegen/types.rs:261`), with `sizeof` of the contents.

### 6.5 Drop, clone, printing, equality

- **Drop:** `Box`: `vt->drop(data)`, then free. `Rc`: when the count reaches zero, the same. Both always need a drop.
- **Clone:** `Rc[dyn T]` shares. `Box[dyn T]` is not `Clone` (E0241); the hint offers `Rc[dyn T]`, or a trait method that returns a new box.
- **`{:?}`** prints the concrete value through the `debug` entry, so "`{:?}` works on every type" stays true.
- **`==`, `<`, `hash`:** not available, unless `hash` is the `dyn` trait's own method.
- **`Box.into_inner` and `Rc.try_unwrap`** on a `dyn`: E0269.

---

## 7. `Rc[T]`

### 7.1 Representation

A pointer straight to the `T`. A 16-byte header holding the count sits just before it, in the same allocation.

- `*p` is the same C as for a box, so `Proj::Deref` needs no change.
- `Rc[Circle]` to `Rc[dyn Shape]` keeps the pointer and the count. All handles share one count, whatever type they show.
- Tested in C with both compilers under the address and undefined-behaviour sanitizers: share, release, drop through the table.

16 bytes keeps the alignment `malloc` gives. The count can't overflow: every handle takes up memory, and there is no way to forget one.

### 7.2 Operations

| Operation | Meaning |
|---|---|
| `Rc.new(x)` | Moves `x` in |
| `r.clone()` | Another handle to the same value |
| `Rc.try_unwrap(r) -> Result[T, Rc[T]]` | The value if this was the only handle, else the handle back |
| `Rc.ptr_eq(&a, &b) -> bool` | Same allocation? |
| `Rc.count(&r) -> int` | How many handles |
| `*r`, `r.field`, `r.method()`, `r[i]`, `&r` as `&T` | Read access, like a box |

They are functions on `Rc`, not methods, so they never hide a method of `T`. `get_mut` would have to return a reference, so it is out. The way to change shared data is to unwrap, change and wrap again, or to copy it with `(*r).clone()`. An `Rc.update(&mut r, fn(v) => ...)` that works only for a single handle can follow once closures exist.

`==`, `<`, `hash` and `{}` look at the contents. `{:?}` prints the contents.

### 7.3 Clone of a struct that holds an `Rc`

The struct gets its own copy of everything except the `Rc`, which is shared. This follows from clone working part by part: an `Rc` needs a drop, so it is among the `owned_parts`, and its clone raises the count. `Vec[Rc[T]]`, `Box[Rc[T]]` and enums work the same way.

So chapter 10's "a clone is deep" becomes "a clone is deep, except that an `Rc` is shared". A clone still can't be used to change the original, because nothing can be changed through an `Rc`. `Rc[File]` is `Clone` even though `File` isn't.

### 7.4 Checker changes

The rule: **anything reached through an `Rc` counts as behind a `&`.** Most of the checker asks `deref_mutability` and gets this for free. The places to change:

| Where | Change |
|---|---|
| `deref_target`, `auto_deref` (`sema/ty.rs:475`) | Look through `Rc` |
| `deref_mutability` (`ty.rs:503`) | `Rc` gives `Some(false)`, and it stays false further in |
| `needs_drop_inner`, `is_copy`, `contains_ref`, `display` | Add `Rc` |
| **`place_mutability`, the `Deref` arm (`expr.rs:460`)** | **`Rc` gives `BehindRef(false)`. Today an unknown type gives `NotPlace`, which `check_mut_borrow` accepts as a temporary (`expr.rs:1516`), so `&mut *rc` would compile** |
| **`ref_coercion` (`expr.rs:958`)** | **Step through `Rc`, but never to `&mut`. `&mut Rc[T]` must not become `&mut T`** |
| `through_ref`, the `Deref` arm (`own.rs:556`) | `Rc` counts, so `let v = *rc` is E0305 |
| Hints in `behind_ref_hint` and `by_value_receiver` (`expr.rs:547`, `own.rs:726`) | "give `r` a `&mut` type" and "`rc.clone().eat()`" are wrong for `Rc` |
| `project_ty` (`fir/fir.rs:287`), `validate`, `pretty` | `Deref` applies to `Rc` |

**The alias checker needs nothing new.** `r` and `*r` are already prefix-related paths. Two handles to one value are different roots, so the checker sees no overlap, and that is safe: the value can't change, and it can't be freed while a borrowed path keeps its own handle in place. If `x` borrows from `*a`, then `a` can't be moved, assigned or passed as `&mut` (E0304 or E0303), so the count stays above zero, whatever happens to other handles.

**Matching** works as for boxes: patterns don't look into an `Rc`, so write `match &*r { ... }`. Walking a shared list works, because a new value is computed before the old one is dropped (`fir/lower.rs:727`):

```ferro
cur = match &*cur { Cons(_, next) => next.clone(), Nil => return }
```

### 7.5 Cycles

**They can't be built in v0.2.** The contents of an `Rc` are fixed when it is made and can only include handles that already existed, so handles always point to older values. `try_unwrap` needs the only handle, so the value it opens isn't part of a cycle either. There are no leaks, and printing always ends (though a heavily shared structure can print very long).

This ends with `Mutex` in v0.4. Weak references should come at the same time.

**Dropping a long chain** of `Rc` or `Box` nodes recurses once per node and can run out of stack. Boxes already have this problem. `ferro` should not try to solve it in v0.2, but the docs should mention it.

---

## 8. Attack programs

These should become tests. "Today" says what guards against it now.

**A1. Use after conversion to `dyn`. Verdict: E0301.** Converting moves the box.
```ferro
let c = Box.new(Circle { r: 1.0 })
let s: Box[dyn Shape] = c
println("{}", c.r)
```

**A2. Swap two `dyn` values of different types. Verdict: E0269.** `mem_call` takes the value type from the pointee (`sema/expr.rs:1366`) and codegen copies `sizeof` that type, so without a check a `Circle` is overwritten with a `Rect`.
```ferro
fn f(a: &mut dyn Shape, b: &mut dyn Shape) { std.mem.swap(a, b) }
```
The same through generics must fail too: `fn swap[T](a: &mut T, b: &mut T)` called with two `&mut dyn Shape` (`T` can't be `dyn`).

**A3. Write through an `Rc`. Verdict: E0302 for each line,** except the coercion, which is E0202. The first is accepted if `place_mutability` is forgotten.
```ferro
var r = Rc.new(1)
bump(&mut *r)
bump(&mut r)        // `&mut Rc[int]` to `&mut int`
var v = Rc.new(vec[1])
v.push(2)
for x in &mut *v { *x = 0 }
```

**A4. Run `drop` twice. Verdict: E0270.**
```ferro
g.drop()
Drop.drop(&mut g)
```

**A5. Take a guarded value apart. Verdict: E0312.** Otherwise `name` has two owners, or `drop` runs on a value with a hole in it.
```ferro
let g = Guard { name: "a" }
let Guard { name } = g
let (Guard { name: n }, k) = (Guard { name: "b" }, 1)
```

**A6. Smuggle a reference out through a type parameter or an impl. Verdict: E0310 for the call, E0266 for the impl.**
```ferro
trait Keep { fn keep(&self) -> Self }
impl Keep for &int { fn keep(&self) -> Self { *self } }
fn id[T](x: T) -> T { x }
let r = id(&n)
```

**A7. Change a vector from the `eq` it is calling. Verdict: E0302.** `contains` runs user code while it walks the buffer. The only way for `eq` to reach the vector is a shared handle, which is read-only.
```ferro
type P struct { all: Rc[Vec[int]] }
impl Eq for P {
    fn eq(&self, o: &P) -> bool { self.all.push(1)
        true }
}
```

**A8. Panic inside `clone`, halfway through a vector. Verdict: compiles; exits 101; sanitizers clean.** The new vector is half filled, but a panic drops nothing.
```ferro
impl Clone for P { fn clone(&self) -> P { if self.n == 2 { panic("no") }
    P { n: self.n } } }
let w = vec[P { n: 1 }, P { n: 2 }].clone()
```

**A9. Clone something with `Drop`. Verdict: E0241, twice.** The second must name `File` as the reason.
```ferro
let a = file.clone()
let b = vec[File { fd: 3 }].clone()
```

**A10. Drop the value a match is looking at. Verdict: E0304.** `other` being the same value makes no difference.
```ferro
var a = Rc.new(Node.Cons(1, Rc.new(Node.Nil)))
let other = a.clone()
match &*a { Cons(_, next) => { a = other
    println("{:?}", next) }
  Nil => {} }
```
`Rc.try_unwrap(a)` in the arm is E0304 too.

**A11. Move a value of unknown size out of its box. Verdict: E0269, and E0306 for `*b`.**
```ferro
let s = Box.into_inner(b)     // b: Box[dyn Shape]
let t = *b
```

**A12. Call a by-value method on a `dyn`. Verdict: E0268 at `Box[dyn Eat]`.**
```ferro
trait Eat { fn eat(self) }
fn f(b: Box[dyn Eat]) { b.eat() }
```

**A13. Change the matched value from a user `==` in a guard. Verdict: E0308.** The guard's operands follow the existing rules for strings.
```ferro
match b { x if p == { b = other()
    q } => {}  _ => {} }
```

**A14. Replace a printed value while its `to_string` is pending. Verdict: E0303.** Handled today for `print` arguments.
```ferro
println("{} {}", p, { p = make()
    1 })
```

**A15. Move out of `self` in a default method. Verdict: E0305 in the trait,** even if every implementor is Copy.
```ferro
trait Twice { fn twice(&self) -> Self { *self } }
```

**A16. Use after move that is harmless for `int`. Verdict: E0301 in the generic body,** even if it is only called with `int`. This fails if the borrow checker runs on specialized code (see 10.1).
```ferro
fn f[T: Display](x: T) { let a = x
    println("{}", x) }
```

**A17. A `drop` that makes a new value of its own type. Verdict: compiles; runs out of stack.** Each replaced value is dropped again. Memory stays correct up to the crash, as with any endless recursion.
```ferro
impl Drop for G { fn drop(&mut self) { let old = std.mem.replace(self, G { n: 0 }) } }
```

**A18. A `cmp` or `hash` that contradicts itself. Verdict: compiles; wrong results or an index panic, never a bad read.** The map and any sort are ordinary Ferro code with checked indices. No built-in may ever trust these functions, for example to leave out a bounds check.

**A19. `Drop` for some instances only. Verdict: E0271.**
```ferro
impl[T: Display] Drop for Stack[T] { fn drop(&mut self) {} }
```

---

## 9. Error codes

The gaps in today's list (E0220, E0222, E0227, E0309) stay unused, in case they were retired. The peer drafts both claim **E0241**: generics for "a type argument doesn't satisfy a bound", closures for "`.clone()` on something that can't be copied". These are one idea, so I propose one code for all three designs: **E0241, a type doesn't implement a trait**. Generics keeps E0242 and E0243, closures keeps E0311, and traits take E0260 to E0272 and E0312.

| Code | Meaning |
|---|---|
| E0241 (shared) | A type doesn't implement a trait: an unmet bound, a field that blocks an empty impl, `.clone()` on a type with `Drop`, a conversion to `dyn` |
| E0260 | A trait used as a type (`fn f(s: Shape)`), or a type used as a trait |
| E0261 | An impl that lacks a required method |
| E0262 | An impl with a function its trait doesn't have |
| E0263 | An impl method whose signature differs from the trait's |
| E0265 | A second impl of a trait for the same type |
| E0266 | An impl on a target that isn't allowed: a type parameter, a reference, `dyn`, specific type arguments, or a built-in trait for a built-in type. Also any impl of `Copy` |
| E0267 | A method name that two traits provide |
| E0268 | A trait that can't be used with `dyn` |
| E0269 | A `dyn` type where the size must be known |
| E0270 | Calling `drop` directly, or `Drop` as a bound or a `dyn` type |
| E0271 | A `Drop` impl that doesn't cover every instance of its type |
| E0272 | A trait feature that isn't supported yet |
| E0312 | A pattern that moves a part out of a value whose type implements `Drop` |

**Existing codes with a wider meaning:** E0204 (unknown trait names), E0212 (duplicate traits, or a trait named like a built-in one), E0218 (hint: implement `Display`), E0219 (hint: ``add `impl Eq for Point {}` ``), E0225 (hint: add a bound), E0230 (hint: define a trait), E0302 and E0305 (behind an `Rc`).

**Existing fail tests that change:** `string_errors.fe:20` (`s < t` becomes valid), the unit tests at `sema/check.rs:1062` (tuples) and `:1743` (strings). These rejected programs become valid; no valid program becomes invalid.

---

## 10. Implementation

### 10.1 What this needs from the generics design

1. **Check moves on the unspecialized body, then specialize.** If FIR were made per instance, `T = int` would turn moves into copies and hide E0301 (A16). The generics draft does it the right way round: borrow check and drop elaboration on the generic body, then specialization, which removes drops that do nothing. That works for traits as it is. "Does nothing" must use the `needs_drop` that knows about `Drop` impls.
2. **One query**, `find_impl(trait, type)`, answering "this impl with these arguments", "built in", "bound number n" or "none, because of ...".
3. **Generated functions add work for the specializer.** Dropping, cloning, comparing or hashing a type can call user code, and a `dyn` table calls all of a trait's methods. The list of instances must grow from "type `X` is dropped" and "`X` becomes `dyn Shape`", not only from calls.
4. **Function symbols need the impl in them.** `m{type}_{name}` (`fir/lower.rs:146`) collides when two traits give one type a method with the same name.
5. Codegen must ignore types that still contain a type parameter. `m.tcx.all()` (`codegen/types.rs:127`, `:263`) visits every interned type.

With the closures draft: function values aren't `Clone`, `Eq`, `Ord` or `Hash`, and `{:?}` prints something like `<fn>`. An owned `fn` only reads its captures, so it can sit in an `Rc` without breaking the no-cycles and no-mutation arguments. A `mut fn` can't be called through an `Rc` (E0302 there), which those arguments rely on.

### 10.2 Changes to generated code

- **Order of output.** `emit_types` writes the bodies of all generated functions before any user function is declared (`codegen/lib.rs:29`). They will call user functions now, so the order becomes types, prototypes, generated functions, user functions.
- **Generate on demand.** Every compound type gets a clone and a debug function today. Clone, eq, cmp and hash don't exist for every type any more, so follow what the program uses.
- **`FirModule` gets a map from (operation, type) to the user function**, and a list of `dyn` tables.
- **Printing passes values by copy** (`write_value`, `codegen/types.rs:682`). `to_string` needs a pointer; the value strings are already C lvalues.
- **`format`** can reuse every `ferro_write_*` function by writing to an `open_memstream` file. That is POSIX, and the build uses `-std=c11`, so `ferro_rt.c` must define `_POSIX_C_SOURCE`.

### 10.3 Tasks

| # | Task | Main files | After |
|---|---|---|---|
| 1 | Make the three catch-alls exhaustive; split code output into types, prototypes, generated functions | `own.rs`, `own/alias.rs`, `codegen/lib.rs`, `codegen/types.rs` | nothing; the first half is also closures' task 0a, the second overlaps generics' task 8 |
| 2 | Syntax: `trait`, `impl X for Y`, `dyn X`; E0272 | `ferro_syntax/{ast,parser,dump}.rs`, `web/src/syntax/ferro.tmLanguage.json` | shares `impl[...]` and bounds with generics |
| 3 | `Rc[T]`, without `dyn` | `ty.rs`, `expr.rs`, `own.rs`, new `sema/rc.rs`, new `lower/rc.rs`, `fir.rs`, `validate.rs`, `codegen/types.rs`, `ferro_rt.*` | 1 |
| 4 | Trait tables: declarations, impls, coherence, signatures, defaults, `find_impl` | new `sema/traits.rs`, `tables.rs`, `check.rs` | 2, generics |
| 5 | Method lookup, qualified calls, trait calls through specialization | new `sema/method.rs` (out of `expr.rs`), `lower.rs`, specializer | 4 |
| 6 | `Eq`, `Ord`, `Hash`, `Ordering`, operators, `contains` | `expr.rs`, `vec.rs`, new `codegen/ops.rs`, `ferro_rt.*` | 5 |
| 7 | `Clone` impls and `Drop`; E0312 | `ty.rs`, `own.rs`, `codegen/types.rs` | 5 |
| 8 | `Display` and `format` | `expr.rs`, `format.rs`, `lower.rs`, `codegen/lib.rs`, `ferro_rt.*` | 5 (`format` alone: any time) |
| 9 | `dyn Trait` | `expr.rs`, new `lower/dyn_.rs`, new `codegen/dyn_.rs`, `validate.rs` | 3, 5, 7 |
| 10 | The hash map example and the new `wordfreq.fe`; all attack programs as tests | `examples/`, `tests/` | 6, 7, 9 |

**In parallel:** 1 and 2 at once. 3 needs no generics, so it can run beside the whole generics effort. 6, 7 and 8 can run together once 5 is done; they meet only in `expr.rs` and `ferro_rt.*`. 4 to 5 is the critical path.

`expr.rs` (1,663 lines) is where all tasks and both peer designs meet. Moving `method_call` out early (task 5) avoids most conflicts.

**Docs, with each task:** new chapters "Traits" and "Sharing with `Rc`"; changes to 5 (printing), 7 (methods), 10 (clone, drops), 11 (boxes), 13 and 14 (operators, `contains`), 17 (codes) and `index.md`. Run the sanitized tests with clang at least once per task: only clang catches wrong function-pointer types.

---

## 11. Questions for the owner

1. **Should `==` on structs need `impl Eq for Point {}`, or work by itself as in Go?** Recommended: need the empty impl. Equality is a promise about meaning, and a hand-written `Eq` must agree with `Hash`. The cost is one line per type, while `clone` and `{:?}` stay automatic.
2. **Should types with `Drop` lose the automatic `.clone()`?** Recommended: yes. The docs say `.clone()` is available on every type, so this narrows a promise, though for no existing program.
3. **Is `format("...", ...)` accepted as a new built-in?** Recommended: yes. `Display` is of little use without it. If not, leave `Display` out of v0.2.
4. **Should `Box[dyn T]` be clonable?** Recommended: no; use `Rc[dyn T]`. Allowing it would force `Clone` on every type that is ever converted.
