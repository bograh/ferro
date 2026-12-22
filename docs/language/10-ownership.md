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
