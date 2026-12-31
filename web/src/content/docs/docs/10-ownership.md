---
title: Ownership and references
description: "Moves, clone, references, the aliasing rules and when memory is freed."
sidebar:
  label: 10. Ownership and references
---

Ferro manages memory without a garbage collector, the way Rust does: every value has one owner, and other code can *borrow* it through a reference. Unlike Rust, Ferro has no lifetimes. References can't be stored or returned, so a reference never outlives the call, `match` or loop that made it.

[Functions](21-closures.md) are values with an owner as well, and what a closure captured belongs to it or is borrowed by it. This chapter covers moves, `.clone()`, references, the aliasing rules, `std.mem.swap` and `std.mem.replace`, and drops, with `std.mem.drop`, which free memory when its owner goes away. Boxes, the values that own heap memory, have [their own chapter](11-boxes.md), and so does [`Rc`](18-rc.md), for values with several owners.

## Moves

Some values are *copied* when you assign or pass them, and the rest are *moved*:

- **Copied:** integers, floats, `bool`, `char`, `()`, references, and tuples made only of these.
- **Moved:** structs, enums (even ones with no data), boxes, `Rc`s, strings, vectors, functions, and tuples that hold any of these. In [generic code](19-generics.md#bounds), a `T` is moved too, unless it has the bound `Copy`.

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
    let q = p           // `p` moves into `q`
    show(q)             // `q` moves into `show`
    println("{:?}", q)  // error[E0301]: use of moved value `q`
}
```

A value moves wherever it is used as a whole: a `let` initializer, the right side of `=`, a function or method argument, a `return` value or block result, a field of a struct literal, an element of a tuple, an enum variant's field, a `break` value, the receiver of a method that takes `self` by value, and a variable that a [closure which is stored](21-closures.md#what-a-closure-captures) captures.

Some uses only look at a value and never move it:

- printing it with `print`, `println` or `eprintln`, or using it in `format`;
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
        println("kept {:?}", p)  // fine: `p` only moved in the other branch
    }
    println("{:?}", p)  // error[E0301]: `p` may have moved above
}
```

A move inside a loop is an error when the loop can come back to it, because the next iteration would use the moved value. Leaving the loop right after the move (with `break` or `return`) is fine.

A `var` that has moved can be given a new value, and then it can be used again:

```ferro
var v = Point { x: 3, y: 4 }
show(v)
v = Point { x: 5, y: 6 }
println("{:?}", v)  // fine
```

Assigning to a field of a moved variable (`v.x = 1`) is still E0301: there is no value to change.

### Only whole variables move

A move takes a whole variable. You can't move a struct, enum or string out of a field (`p.at`, `t.0`, E0306), out of a box (`*b`, E0306; use `Box.into_inner(b)`), out of a vector (`v[i]`, E0306; use [`v.remove(i)`](14-vectors.md#elements-cant-be-moved-out)), or out of something you only borrowed (`*r`, `r.at` with `r: &T`, `self.at` in a `&self` method, E0305). The value in an [`Rc`](18-rc.md#taking-the-value-out) can't be moved out either (E0305). Reading Copy fields is always fine, and so is borrowing:

```ferro
fn first(l: &Line) -> Point {
    l.a  // error[E0305]: `l` is only borrowed
}

fn split(l: Line) -> Point {
    let a = l.a    // error[E0306]: cannot move `l.a` out of `l`
    let n = l.a.x  // fine: `int` is copied
    a
}
```

To get the field anyway, there are three ways:

- swap another value in with [`std.mem.replace`](#swapping-and-replacing-values): `let a = std.mem.replace(&mut l.a, Point { x: 0, y: 0 })`. This also works through a `&mut` reference;
- copy it with `.clone()`;
- take the whole value apart with a pattern: `let Line { a, b } = l` moves `l` and gives you both fields. A type that implements [`Drop`](20-traits.md#your-own-drop) can't be taken apart (E0312).

A method that takes `self` by value moves its receiver, so it can't be called through a reference either (E0305). Call it on a copy: `r.clone().into_pair()`.

### Patterns and moves

A pattern in `match`, `if let`, `while let` or `let` binds parts of a value. Parts that are copied (scalars, references) are just read. If a pattern binds a struct or an enum *by value*, it takes the matched value apart, so the whole value moves, but only on the path where that arm runs:

```ferro
let s = Shape.Seg(Point { x: 0, y: 0 }, Point { x: 2, y: 3 })
match s {
    Circle(_, r) => println("radius {}", r)  // only copies `r`
    Seg(a, b) => show(a)                     // moves `s`
    Empty => {}
}
```

After this `match`, `s` may have moved, so using it is E0301. If no arm binds a struct or enum by value, the value is left as it was and can be used afterwards. Matching on a reference never moves: its bindings are references (see [Matching on references](#matching-on-references)).

A pattern can only take apart a whole variable, or a value computed on the spot such as a function result. Matching on a field (`match l.a`) with a pattern that would move is E0306, and matching on `*r` is E0305. Match on `&l.a` or `r` instead to bind references, or take the value out first: `match std.mem.replace(r, Shape.Empty) { ... }` (see [Swapping and replacing values](#swapping-and-replacing-values)).

A `while let` that moves its value needs a new one before the next iteration:

```ferro
var st = State.Running(Point { x: 0, y: 1 })
while let Running(p) = st {
    st = step(Running(p))  // `st` moved above; give it a new value
}
```

A guard may read the variables its arm binds, but not move them (E0307). If the guard fails, the next arm is tried on the same value, which is still needed whole:

```ferro
match st {
    Running(p) if p.x >= 3 => Done(p.x)  // fine: reads `p`
    Running(p) if finish(p) => Done(0)   // error[E0307]: moves `p`
    other => other
}
```

## `.clone()`

Almost every value has a `.clone()` method that returns a copy of it. (In [generic code](19-generics.md#bounds), a `T` needs the bound `Clone`.) It borrows its receiver, so the original stays usable:

```ferro
let a = Point { x: 1, y: 2 }
let b = a.clone()
show(a)
show(b)
```

`.clone()` works on structs, enums, tuples, boxes, strings and scalars, and looks through references: on a `r: &Point`, `r.clone()` is a `Point`.

A type can say what its copies are with an impl of the trait [`Clone`](20-traits.md#cloning-and-dropping). Then every clone uses it, also of a value that *contains* one: a struct field, a tuple element, a variant's field, an element of a vector, or the contents of a box. Everything else is copied field by field:

```ferro
type Counter struct { n: int }
type Wrapper struct { c: Counter }

impl Clone for Counter {
    fn clone(&self) -> Counter { Counter { n: self.n + 100 } }
}

fn main() {
    let c = Counter { n: 1 }
    let w = Wrapper { c: Counter { n: 2 } }
    println("{:?}", c.clone())  // Counter { n: 101 }
    println("{:?}", w.clone())  // Wrapper { c: Counter { n: 102 } }
}
```

A method called `clone` in an ordinary `impl` block is just a method. `c.clone()` calls it, but the clone of a value that contains `c` doesn't.

A type with an impl of [`Drop`](20-traits.md#your-own-drop), and any type that contains one, has a `.clone()` only if it also has an impl of `Clone` (E0241). A [function](21-closures.md#the-rules-of-ownership) has none, and neither has a type that contains one, unless its own impl of `Clone` says what to do.

A clone is deep: cloning a value that holds boxes copies what they point to, too, so the clone and the original can change independently. Cloning a box gives a new box; see [Cloning](11-boxes.md#cloning).

The exception is [`Rc`](18-rc.md), which is there to be shared: cloning an `Rc` gives another handle to the same value, and so does cloning a value that holds one. What is shared this way is read-only, so a change to the clone never shows in the original.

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
    println("{} {}", x, y)  // 2 1
}
```

Through a `&mut` reference you can assign (`*r = v`) and use compound assignment (`*r += 1`). Through a `&` reference you can only read.

`&`, `&mut` and `*` are prefix operators, like `-` and `!`, so `*a + *b` adds the two values pointed to. Other operators don't look through references: write `*a == *b`, not `a == b` (E0219). Applying `*` to something that isn't a reference, a [box](11-boxes.md) or an [`Rc`](18-rc.md) is E0219 as well.

### Automatic dereferencing

Field access and method calls go through references automatically, however many there are, and through [boxes](11-boxes.md#fields-and-methods-through-boxes) and [`Rc`s](18-rc.md#reading) too:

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
    p.x += dx   // the same as (*p).x += dx
    p.shift(1)  // the method borrows *p again
}
```

A `&mut T` parameter can be passed on to another function that takes `&mut T` or `&T`, and it can call both `&self` and `&mut self` methods. A `&T` can only call `&self` methods.

### Passing references to functions

Where a function, method or associated function takes `&T` or `&mut T`, an argument that is another kind of reference is converted automatically, as long as the conversion gives no more access than the argument had:

| Argument | Can be passed as |
|---|---|
| `&mut T` | `&T` |
| `&Box[T]` | `&T` |
| `&mut Box[T]` | `&mut T` or `&T` |
| `&Rc[T]` or `&mut Rc[T]` | `&T` |
| `&f` or `&mut f`, with a function `f` | `&fn(..)` or `&mut fn(..)`; see [chapter 21](21-closures.md#the-four-types) |

The box and `Rc` rows work through any number of them: a `&Box[Box[T]]` can be passed as `&T`. A `&T` can never be passed as `&mut T` (E0202).

This is what makes recursive functions over [boxed trees](11-boxes.md#recursive-types) read naturally. Matching on a `&Tree` binds the subtrees as `&Box[Tree]` references, and they can be passed straight back to the function:

```ferro
type Tree enum {
    Leaf
    Node(left: Box[Tree], val: int, right: Box[Tree])
}

fn sum(t: &Tree) -> int {
    match t {
        Leaf => 0
        Node(l, v, r) => sum(l) + v + sum(r)    // `l` and `r` are `&Box[Tree]`
    }
}

fn show(p: &Point) { ... }

fn grow(p: &mut Point, b: Box[Tree]) {
    show(p)                // `&mut Point` passed as `&Point`
    println("{}", sum(&b)) // `&Box[Tree]` passed as `&Tree`
}
```

A converted argument is a new borrow of what the reference points to, of the kind the parameter asks for: passing `p: &mut Point` as `&Point` borrows `*p` shared for the call, so `show_both(p, p)` with two `&Point` parameters is fine. An explicit `&mut x` is a mutable borrow wherever it is passed, so `show_both(&mut x, &x)` is E0303; write `&x` when the call only reads.

The conversions apply to call arguments only. Elsewhere, such as the value matched by `match`, write the borrow you need: `match &*b` or `match &**r`. Method receivers need no conversion: they already look through references and boxes.

### Mutable borrows need a mutable place

`&mut place` needs a place you are allowed to modify: a `var` variable (or a part of one), or something reached through a `&mut` reference. Otherwise it is E0302:

```ferro
fn read_only(p: &Point, n: &mut int) {
    let x = 1
    bump(&mut x)    // error[E0302]: `x` is not declared as mutable
    bump(&mut p.x)  // error[E0302]: `p.x` is behind a `&` reference
    p.x = 5         // error[E0302]: cannot assign through a `&` reference
    *n = 5          // fine: `n` is `&mut int`
    bump(n)         // fine: passes the reference on
}
```

The parameter `n` itself can't be reassigned, because parameters are never `var`, but what it points to can be changed. For the same reason `&mut n` is E0302: `n` is already the `&mut` reference you want, so pass `n` itself. With `v: &mut Vec[int]`, likewise, loop with `for x in v`, not `for x in &mut v`.

A `&mut` reference reached through a `&` reference only allows reading, however deep it is. Matching on `&n` binds `q` as a `&&mut int`, and through `q` the `int` can be read but not changed. The `&mut` can't be copied out to change it elsewhere either:

```ferro
fn read(r: &int) -> int { *r }
fn bump(r: &mut int) { *r += 1 }

fn sneaky(n: &mut int) {
    match &n {
        q => {
            println("{}", **q)  // fine: reading
            read(*q)            // fine: passed on as `&int`
            **q = 5             // error[E0302]: `**q` is behind a `&` reference
            bump(*q)            // error[E0302]: cannot reborrow `*q` as mutable
            match *q {          // error[E0302]: `x` would get a `&mut int`
                x => *x = 5
            }
        }
    }
}
```

The same goes for `(**q).x = 1` and for `&mut self` methods called on `**q` or `*q`. To change the value, match on `n` itself, or on `&mut n`.

A value that isn't a place, such as `&5` or `&mut f()`, borrows a temporary that lives until the end of the call.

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

A `&` or `&mut` expression can only appear in three positions:

- as an argument of a call, including method calls and `print`/`println`/`eprintln`/`format`;
- as the value matched by `match`, `if let` or `while let`;
- as what a `for` loop iterates over: `for x in &v`.

Anywhere else, such as `let r = &x`, `(1, &x)` or `(&x).method()`, it is E0310. A `let` or `var` variable can't hold a reference either, even one that came from a parameter (`let q = p`), and neither can a tuple. A reference can't stand for a type parameter either: see [Generics](19-generics.md#no-references-as-type-arguments).

The types of borrowed functions, `&fn(..)` and `&mut fn(..)`, are references in this sense and follow the same rules. A closure can't return a reference, and one that is stored can't capture one; both are E0310.

Parameters, the variables bound by `match`, `if let` and `while let` patterns, and the variables of `for` loops over vectors are the only variables that hold references.

## Matching on references

Matching on `&x` or `&mut x` looks at `x` without copying it. Variables bound in the pattern copy fields that are scalars (and tuples of them), and borrow other fields with a reference of the same kind:

```ferro
var s = Shape.Circle(Point { x: 1, y: 1 }, 2.5)
match &mut s {
    Circle(c, r) => c.x = 100  // `c` is `&mut Point`, `r` is a copied `f64`
    _ => {}
}
if let Circle(c, _) = &s {
    println("{}", c.x)  // 100
}
```

The same happens when the value matched is already a reference, such as a `&self` receiver or a `&T` parameter. See [Matching through references](09-pattern-matching.md#matching-through-references) in chapter 9.

## Aliasing

A `&mut` reference is the only way to reach its place while it exists, and the place behind a `&` reference doesn't change while it exists. These are Rust's borrowing rules. Since references in Ferro live only for one call, one `match` arm or one loop, the compiler checks them without lifetimes, in two places.

Two places *overlap* when one is part of the other: `p` and `p.x` overlap, `p.x` and `p.y` don't, and `r.x` (with `r: &Point`) is part of `*r`. An index is only known when the program runs, so every element of a vector counts as the same place: `v[0]` and `v[1]` overlap each other and `v`, and so do `v[0].x` and `v[1].y`. A reference passed as an argument borrows what it points to, with its own mutability, or with the parameter's if it is [converted](#passing-references-to-functions): a `&mut` passed as `&T` borrows shared.

### Within one call (E0303)

The borrows that a call's arguments pass to it last until the call returns. While they last, the other arguments of the same call may not conflict with them:

- a place borrowed `&mut` can't be used by another argument at all: not borrowed again, read, moved or assigned;
- a place borrowed `&` can be borrowed `&` again and read, but not borrowed `&mut`, moved or assigned.

```ferro
fn swap(a: &mut int, b: &mut int) { ... }
fn show(p: &Point, n: int) { ... }
fn grow(p: &mut Point, n: int) { ... }

var p = Point { x: 1, y: 2 }
swap(&mut p.x, &mut p.y)       // fine: different fields
show(&p, p.x)                  // fine: reading next to a `&` borrow
swap(&mut p.x, &mut p.x)       // error[E0303]: `p.x` borrowed as mutable twice
swap(&mut v[0], &mut v[1])     // error[E0303]: elements of one vector overlap
grow(&mut p, p.x)              // error[E0303]: `p.x` is read while `p` is borrowed `&mut`
```

This covers functions, methods, associated functions and built-ins:

- **Receivers.** A method's `self` is its first argument, so `a.absorb(&mut a)` and `a.take_from(&a)` (with `&mut self`) are E0303. The other arguments may still read the receiver, because they are evaluated before the method borrows it: `p.set_x(p.x + 1)` is fine.
- **`&mut` parameters.** Passing the same `&mut` reference twice as `&mut` is E0303: `swap(r, r)`. Passing it twice as `&T` is fine.
- **Printing.** `print`, `println`, `eprintln` and `format` borrow their arguments, so `println("{:?} {}", p, { p = q; 1 })` is E0303: `p` would be printed after it changed.
- **Nested calls.** A borrow made inside a nested call ends when that call returns, because no function returns a reference. `add(bump(&mut n), &mut n)` is fine: `bump` is done with `n` before the second argument borrows it. Order matters the other way round: in `add(&mut n, bump(&mut n))`, the first borrow is still live when `bump` runs.
- **References out of blocks and branches.** A reference that a block, `if`, `match` or `loop` yields still borrows what it points to: `both({v}, v)` and `both(loop { if c { break v }; spin() }, v)` pass `*v` twice. So does a place reached through one: `mixed(&mut {b}.items, &b.items)` is E0303.
- **Closures.** A closure written as an argument for a `&fn(..)` or `&mut fn(..)` borrows everything its body uses until the call returns, because the function may run it at any time: `&` what it reads, `&mut` what it changes. So `each(&v, fn(x) { v.push(*x) })` is E0303. A closure for a `fn(..)` owns what it captures instead, and moves it.
- **The function that is called.** In `f(a, b)` with a function value `f`, or `h.run(a)` with one in a field, the function is borrowed too, last of all: `&` for a `fn`, `&mut` for a `mut fn`. So a function can't be replaced or freed while it runs: `r.go(&mut r)` is E0303. `f(f(1))` is fine, because the inner call is over when the outer one starts.
- **Compound assignment.** `a += b` on strings is checked like a call to a `&mut self` method on `a`: the right side may read `a` (`s += s`), but not change it or what holds it (`v[i] += { v.clear(); "x" }`). See [Strings](13-strings.md#operators).
- **Matches in arguments.** The borrow made by the value a `match` or `if let` looks at ends with the `match`, as long as no reference can come out of it: `show(match &mut p { Point { x, y } => x + y }, &p)` is fine. If the `match` gives a reference, as in `f(match r { x => x }, &**r)`, or passes one out of an enclosing `loop` with `break`, the borrow lasts for the whole call. The borrow of a `while let` always ends with the loop.

To fix an E0303, copy the value you need into a variable before the call, borrow only the fields the call needs, or pass a `.clone()`.

### While a match binding borrows (E0304)

Matching on a reference makes the pattern's bindings borrow from the matched place: in `match &mut t { Node(l, _) => ... }`, `l` is a reference into `t`. For the rest of the arm (its guard and its body), the matched place stays borrowed:

- you can't move it, assign to it or borrow it `&mut`, which includes calling a `&mut self` method on it and passing on the `&mut` reference you matched on;
- if the bindings are `&mut` references, you can't borrow it `&` either, which includes printing it.

```ferro
type Tree enum {
    Node(left: Point, right: Point)
    Leaf
}

fn prune(t: &mut Tree) {
    match t {
        Node(l, _) => {
            *t = Tree.Leaf  // error[E0304]: `l` still borrows from `*t`
            l.x += 1
        }
        Leaf => {}
    }
}
```

Change the value through the bindings instead, or after the `match`. Once the arm ends, the place is free again:

```ferro
var t = Tree.Node(Point { x: 1, y: 2 }, Point { x: 3, y: 4 })
match &mut t {
    Node(l, r) => {
        l.x = 100  // fine: through the bindings
        r.y += l.x
    }
    Leaf => {}
}
t = Tree.Leaf  // fine: the arm is over
```

Changing the matched place in a guard is a separate error, E0308, which applies to every guard, whatever its arm binds: see [Guards](09-pattern-matching.md#guards).

### While a loop variable borrows (E0304)

A [`for` loop over a vector](14-vectors.md#iterating) works the same way. Its variable is a reference to each element in turn, so the vector is borrowed for the whole loop, from the first iteration to the last, `&` or `&mut` as the loop says. In the body:

- you can't move the vector, assign to it or to an element, or borrow it `&mut`, which includes calling a `&mut self` method on it such as `push` or `clear`;
- in a `for x in &mut v` loop, you can't borrow it `&` either, which includes `v.len()` and printing it.

```ferro
fn refill(v: &mut Vec[int]) {
    for x in v {
        if *x == 0 {
            v.push(1)  // error[E0304]: the loop variable `x` borrows from `*v`
        }
    }
}
```

The rule covers everything in the body, including nested loops and matches, and it holds even when the loop variable is `_`: the loop itself reads the vector's elements. Unlike a match arm, a loop borrows the vector even if its elements are scalars: the loop variable is a reference, not a copy. A loop over a temporary vector, `for c in &s.chars()` or `for x in &make(&v)`, borrows no variable, so `s` and `v` may change in the body.

A reference doesn't have to be written as a place to borrow. When a `for` loop, `match`, `if let` or `while let` works on a reference that comes out of a block, `if`, `match` or `loop` (`for x in {v}`, `for x in if c { v } else { w }`, `match loop { break r } { ... }`), or on a place reached through one (`&{b}.items`, `&*{v}`), it borrows every place the reference may point to: here `*v` and `*w`, `*r`, `*b` and `*v`. Changing any of them in the body is E0304, and in a guard E0308.

The check is conservative: the whole matched place is borrowed, not just the part a binding points to. Arms whose bindings are all copies (scalar fields) don't borrow anything, so they may change the matched place. With `&` bindings, reading the matched place, borrowing it `&` again and printing it are all fine.

## Swapping and replacing values

Only whole variables move, so a struct can't be moved out of a field, out of a box, or out from behind a `&mut` reference. Two functions move such values by leaving another valid value in their place:

- `std.mem.swap(&mut a, &mut b)` exchanges two values of the same type.
- `std.mem.replace(&mut place, value)` puts `value` in `place` and returns the value that was there.

```ferro
type Named struct {
    id: int
    at: Box[Point]
}

fn main() {
    var x = 1
    var y = 2
    std.mem.swap(&mut x, &mut y)  // x is 2, y is 1

    var n = Named { id: 1, at: Box.new(Point { x: 3, y: 4 }) }
    let at = std.mem.replace(&mut n.at, Box.new(Point { x: 0, y: 0 }))
    println("{:?} {:?}", at, n)  // Point { x: 3, y: 4 } Named { id: 1, at: Point { x: 0, y: 0 } }
}
```

Through a `&mut` parameter, `replace` takes the whole value out, so it can be rebuilt and put back:

```ferro
type List enum {
    Cons(head: int, tail: Box[List])
    Nil
}

fn push_front(l: &mut List, v: int) {
    let old = std.mem.replace(l, List.Nil)
    *l = List.Cons(v, Box.new(old))
}
```

Nothing is dropped by either function: values only change places. The value `replace` returns is dropped like any other if you don't keep it, so `std.mem.replace(&mut n.at, b)` on a line of its own frees the old box.

The type `T` comes from the first argument, which must be a `&mut T` (E0202 for a `&T` or a value, E0302 for a place that isn't mutable). The second argument of `swap` is converted like any [reference argument](#passing-references-to-functions), so `std.mem.swap(&mut point, &mut boxed_point)` works.

Both are calls, so the [aliasing rules](#within-one-call-e0303) apply: the two arguments can't overlap. `std.mem.swap(&mut a, &mut a)` and `std.mem.replace(&mut p, p)` are E0303, while `std.mem.swap(&mut p.x, &mut p.y)` swaps two different fields.

`std` is not a module you can use on its own: its functions are always called by their full path. `std` by itself is E0201, and so is a module other than `std.mem`. A function that `std.mem` doesn't have is E0225. [`std.mem.drop`](#dropping-a-value-early) drops a value before the end of its block. [`std.mem.take`](13-strings.md#stdmemtake) takes a `String`, an `Option` or a `Vec` out and leaves `""`, `None` or an empty vector behind. To exchange two elements of one vector, use its [`swap(i, j)`](14-vectors.md#methods) method.

## Drops

When the owner of a value goes away, the value is *dropped*: every box, string and vector it holds is freed, along with what the box or vector holds. A value in an [`Rc`](18-rc.md#when-it-is-freed) is dropped with the last of its owners. There is no garbage collector and no manual freeing; the compiler inserts the drops. A vector drops its elements in order, then frees its buffer.

A value is dropped exactly once, when its owner goes away:

- **Variables** are dropped at the end of the block that declares them, in reverse order of declaration. Parameters are dropped when the function returns, after its variables, also the last one first.
- **`break`, `continue` and `return`** drop the variables of every block they leave.
- **Assignment** drops the old value: after `b = Box.new(2)`, the box `b` held before is freed. This also works for fields (`p.b = ...`), for `*b = ...`, for vector elements (`v[i] = ...`), and through `&mut` references.
- **Temporaries**, the values of expressions that aren't stored anywhere, are dropped at the end of their statement: `make()` on a line of its own, `let _ = make()`, the pair in `make_pair().1`, or the box in `*Box.new(5) + 1`. If there are several, the last one goes first. Temporaries in an `if` or `while` condition, a match guard, a block's last expression, or a match arm are dropped at the end of that condition, guard, expression or arm.
- **A value matched by `match` or `if let`** that is a temporary lives until the end of the statement; for `while let`, until the end of each iteration.

A value drops what it holds in order: the fields of a struct, tuple or variant as they are declared, and the elements of a vector from the first to the last.

A type can run code of its own when a value is dropped, with an impl of the trait [`Drop`](20-traits.md#your-own-drop). It runs before the fields are dropped:

```ferro
type Guard struct { name: String }

impl Drop for Guard {
    fn drop(&mut self) { println("bye {}", self.name) }
}

fn main() {
    let a = Guard { name: "a" }
    var b = Guard { name: "b" }
    b = Guard { name: "c" }  // bye b
    println("end")           // end, bye c, bye a
}
```

A value that has moved is not dropped where it was: its new owner drops it. When a value may or may not have moved, depending on the path the program took, the compiler keeps track at run time:

```ferro
fn take(b: Box[int]) {}

fn main() {
    let a = Box.new(1)
    if cond() {
        take(a)  // `take` drops the box when it returns
    }
}  // `a` is dropped here only if it didn't move
```

When a pattern takes a value apart, the parts that its bindings took are dropped with the bindings. The parts it matched with `_` or left out with `..` are dropped when the arm starts:

```ferro
match shape {
    Rect(w, _) => use(w)  // the second box is dropped as the arm starts
    Circle(r) => use(r)
    Empty => {}
}
```

A part whose type implements `Drop` can't be taken apart in turn, because its `drop` may need all of it: a pattern that moves something out of it is E0312. It is taken whole, or dropped when the arm starts.

When a match guard fails, nothing is dropped: the next arm gets the value whole.

A `panic` ends the program at once, without dropping anything. The operating system reclaims the memory.

### Dropping a value early

`std.mem.drop(x)` moves `x` in and drops it there, before the end of its block. It frees memory early, or runs a [`Drop`](20-traits.md#your-own-drop) at a chosen point:

```ferro
fn main() {
    let a = Guard { name: "a" }
    let b = Guard { name: "b" }
    std.mem.drop(a)  // bye a
    println("end")   // end, bye b
}
```

It is a move like any other: using `x` afterwards is E0301, and if the call may or may not run, `x` is dropped at the end of its block only if it didn't. For an `Rc`, it drops one handle; the value goes with the last one. A reference can't be dropped: `std.mem.drop(&x)` and `std.mem.drop(r)` with `r` a reference are E0310.

