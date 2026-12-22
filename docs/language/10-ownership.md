# 10. Ownership and references

Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call or `match` that made it.

This chapter is being written together with the feature. Moves, `.clone()` and references work today. The aliasing rules, `Box` and drops are *planned* (Plan 3; see [below](#still-to-come-planned)).

## Moves

Some values are *copied* when you assign or pass them, and the rest are *moved*:

- **Copied:** integers, floats, `bool`, `char`, `()`, references, and tuples made only of these.
- **Moved:** structs, enums (even ones with no data), and tuples that hold a struct or an enum.

After a value has moved, the variable it came from can't be used any more. Using it is E0301:

```ferro
type Point struct {
    x: int
    y: int
}

fn show(p: Point) {
    println("{:?}", p)
}

fn main() {
    let p = Point { x: 1, y: 2 }
    let q = p              // `p` moves into `q`
    show(q)                // `q` moves into `show`
    println("{:?}", q)     // error[E0301]: use of moved value `q`
}
```

A value moves wherever it is used as a whole: a `let` initializer, the right side of `=`, a function or method argument, a `return` value or block result, a field of a struct literal, an element of a tuple, an enum variant's field, a `break` value, and the receiver of a method that takes `self` by value.

Some uses only look at a value and never move it:

- printing it with `print`, `println` or `eprintln`;
- borrowing it with `&` or `&mut`, and calling `&self` or `&mut self` methods on it;
- reading one of its fields, such as `p.x`;
- `.clone()`;
- matching on it, unless a pattern takes a struct or enum out of it (see [below](#patterns-and-moves)).

### Moves follow the flow of the program

The compiler tracks moves through `if`, `match` and loops. A value moved in one branch can still be used in the other, but not after the branches join:

```ferro
fn main() {
    let p = Point { x: 1, y: 2 }
    if p.x > 0 {
        show(p)
    } else {
        println("kept {:?}", p)    // fine: `p` only moved in the other branch
    }
    println("{:?}", p)             // error[E0301]: `p` may have moved above
}
```

A move inside a loop is an error when the loop can come back to it, because the next iteration would use the moved value. Leaving the loop right after the move (with `break` or `return`) is fine.

A `var` that has moved can be given a new value, and then it can be used again:

```ferro
var v = Point { x: 3, y: 4 }
show(v)
v = Point { x: 5, y: 6 }
println("{:?}", v)             // fine
```

Assigning to a field of a moved variable (`v.x = 1`) is still E0301: there is no value to change.

### Only whole variables move

A move takes a whole variable. You can't move a struct or enum out of a field (`p.at`, `t.0`, E0306) or out of something you only borrowed (`*r`, `r.at` with `r: &T`, `self.at` in a `&self` method, E0305). Reading Copy fields is always fine, and so is borrowing:

```ferro
fn first(l: &Line) -> Point {
    l.a                    // error[E0305]: `l` is only borrowed
}

fn split(l: Line) -> Point {
    let a = l.a            // error[E0306]: cannot move `l.a` out of `l`
    let n = l.a.x          // fine: `int` is copied
    a
}
```

To get the field anyway, copy it with `.clone()`, or take the whole value apart with a pattern: `let Line { a, b } = l` moves `l` and gives you both fields.

A method that takes `self` by value moves its receiver, so it can't be called through a reference either (E0305). Call it on a copy: `r.clone().into_pair()`.

### Patterns and moves

A pattern in `match`, `if let`, `while let` or `let` binds parts of a value. Parts that are copied (scalars, references) are just read. If a pattern binds a struct or an enum *by value*, it takes the matched value apart, so the whole value moves, but only on the path where that arm runs:

```ferro
let s = Shape.Seg(Point { x: 0, y: 0 }, Point { x: 2, y: 3 })
match s {
    Circle(_, r) => println("radius {}", r)    // only copies `r`
    Seg(a, b) => show(a)                       // moves `s`
    Empty => {}
}
```

After this `match`, `s` may have moved, so using it is E0301. If no arm binds a struct or enum by value, the value is left as it was and can be used afterwards. Matching on a reference never moves: its bindings are references (see [Matching on references](#matching-on-references)).

A pattern can only take apart a whole variable, or a value computed on the spot such as a function result. Matching on a field (`match l.a`) with a pattern that would move is E0306, and matching on `*r` is E0305. Match on `&l.a` or `r` instead to bind references.

A `while let` that moves its value needs a new one before the next iteration:

```ferro
var st = State.Running(Point { x: 0, y: 1 })
while let Running(p) = st {
    st = step(Running(p))     // `st` moved above; give it a new value
}
```

A guard may read the variables its arm binds, but not move them (E0307). If the guard fails, the next arm is tried on the same value, which is still needed whole:

```ferro
match st {
    Running(p) if p.x >= 3 => Done(p.x)    // fine: reads `p`
    Running(p) if finish(p) => Done(0)     // error[E0307]: moves `p`
    other => other
}
```

## `.clone()`

Every value has a `.clone()` method that returns a copy of it. It borrows its receiver, so the original stays usable:

```ferro
let a = Point { x: 1, y: 2 }
let b = a.clone()
show(a)
show(b)
```

`.clone()` works on structs, enums, tuples and scalars, and looks through references: on a `r: &Point`, `r.clone()` is a `Point`. A type that defines its own `clone` method uses that one instead.

Today every value is stored inline, so a clone is a plain copy of the bytes. Once `Box` arrives (Plan 3), cloning a value that holds boxes copies what they point to, too.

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

## Still to come (*planned*)

The rest of Plan 3 adds:

- **Aliasing rules.** Within one call, a place borrowed with `&mut` can't be used by any other argument. While a `match` binding borrows a place, that place can't be changed.
- **`Box[T]`** for heap allocation and recursive types, with deterministic **drops** that free memory at the end of a scope.
