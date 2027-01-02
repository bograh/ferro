---
title: Functions as values and closures
description: "Passing and storing functions, writing them in place, what they capture, and the methods that take them."
sidebar:
  label: 21. Functions as values and closures
---

A function is a value. It can be passed to another function, stored in a variable, a field or a vector, and called from there. A **closure** is a function that is written where it is needed, and that can use the variables around it:

```ferro
fn apply(f: fn(int) -> int, x: int) -> int {
    f(x)
}

fn double(x: int) -> int { x * 2 }

fn main() {
    println("{}", apply(double, 4))  // 8
    let n = 10
    println("{}", apply(fn(x) => x + n, 4))  // 14
}
```

## Function types

`fn(int, String) -> bool` is the type of functions that take an `int` and a `String` and return a `bool`. Without `->`, the function returns `()`. Two function types are the same if their parameters and results are.

A named function, a method and a function of a trait can all be used as values. A method takes its receiver as the first argument, written the way it is declared:

```ferro
type Rect struct { w: int, h: int }

impl Rect {
    fn area(&self) -> int { self.w * self.h }
    fn square(n: int) -> Rect { Rect { w: n, h: n } }
}

fn negate(x: int) -> int { -x }
fn same[T](x: T) -> T { x }

fn main() {
    let f = Rect.area           // fn(&Rect) -> int
    let make = Rect.square      // fn(int) -> Rect
    println("{}", f(&make(3)))  // 9
    let steps = vec[negate, same[int], fn(x) => x + 1]
    var x = 5
    for step in &steps { x = step(x) }
    println("{}", x)  // -4
}
```

A generic function needs its type arguments, `same[int]`, unless the expected type says what they are: `let f: fn(int) -> int = same` works, and so does passing `same` where a `fn(int) -> int` is expected.

The built-in functions, such as `println`, the methods of built-in types, such as `String.len`, and the built-in traits' methods can't be used as values (E0207). Write a closure that calls them: `fn(s: &String) => s.len()`. A method can't be tied to a value without a call either: `r.area` is E0224, and `fn() => r.area()` is the way to write it.

A function in a field is called like a method, `button.on_click(3)`:

```ferro
type Button struct {
    label: String
    on_click: fn(int) -> String
}

fn main() {
    let name = "Ada"
    let b = Button { label: "hello", on_click: fn(n) => format("{} clicked {} times", name, n) }
    println("{}: {}", b.label, b.on_click(3))  // hello: Ada clicked 3 times
}
```

The type can't have a method of its own with the name of such a field (E0212). If one of its [traits](20-traits.md) has one, `b.on_click(3)` still means the field.

## Closures

A closure is written like a function without a name. After its parameters comes either `=>` and one expression, or a block:

```ferro
let add = fn(a: int, b: int) => a + b
let describe = fn(n: int) -> String {
    if n < 0 { return "negative" }
    "not negative"
}
println("{} {}", add(1, 2), describe(-5))  // 3 negative
```

- **Parameter types** can be left out where the expected type says what they are: in an argument for a parameter with a function type, a field, or a `let` with an annotation. Otherwise they are E0237, "type annotations needed": `let f = fn(x) => x` doesn't say what `x` is.
- **The result type** is only needed when the body doesn't make it clear, as with `None` or `Err(..)`. It goes with a block: `fn(s: &String) -> Option[int] { ... }`.
- **`_`** stands for a parameter that isn't used: `fn(_, y) => y`.
- **`return` and `?`** leave the closure, not the function around it. `break` and `continue` can't leave a closure (E0209).
- **A closure can't call itself**, because it has no name inside its own body. Write a named function for that.
- **It can't return a reference** (E0310), just as a named function can't. `fn(u) => u.name.clone()` returns a copy.
- **`var x`** makes a parameter mutable inside the body: `fn(var n: int) -> int { n += 1; n }`.

### Parameters that are patterns

A parameter can be a pattern that matches every value, as in [`let`](09-pattern-matching.md#patterns-in-let): a tuple, a struct, nested ones, with `_` and `var` inside, with or without a type:

```ferro
let pairs = vec[(1, 2), (3, 4)]
println("{:?}", pairs.map(fn((a, b)) => a + b))  // [3, 7]
let area = fn(Point { x, y }: Point) => x * y
let join = fn((var a, b): (String, String)) -> String {
    a.push_str(&b)
    a
}
```

The pattern takes the parameter apart as a `match` with one arm would. A parameter that is a reference, such as the `&(int, int)` that `map` passes, is matched through the reference: scalars are copied, and other parts are bound as references (see [Matching through references](09-pattern-matching.md#matching-through-references)). An owned parameter is moved apart, and a part of a type that implements `Drop` can't be moved out (E0312). A pattern that can fail, such as `fn(Some(n)) => n`, is E0401: take the parameter whole and use `match` or `if let` in the body. A pattern with a name in it twice is E0406.

What the closure captures, and whether it owns or borrows it, doesn't depend on how its parameters are written.

## What a closure captures

A closure *captures* the outer variables that it uses. How depends on where the closure is written.

**A closure that is stored owns what it captures.** It moves values in, and copies numbers and other [Copy](10-ownership.md#moves) values, at the moment it is made. Afterwards it is independent of the variables outside:

```ferro
fn counter_text(label: String) -> fn(int) -> String {
    fn(n) => format("{}: {}", label, n)  // takes `label`
}

fn main() {
    let show = counter_text("apples")
    println("{}", show(3))  // apples: 3

    var n = 1
    let old = fn() => n  // a copy of `n`, which is 1
    n = 2
    println("{} {}", old(), n)  // 1 2

    let names = vec["ann", "bob"]
    let count = fn() => names.len()  // takes `names`
    println("{}", count())           // 2
    println("{:?}", names)           // error[E0301]: `names` moved into the closure
}
```

"Stored" means anything but a direct argument for one of the borrowed types below: a `let`, a field, an element, a return value, or an argument for a parameter of type `fn(..)`. To keep a value and capture it too, make a copy first: `let mine = names.clone()`.

**A closure that is passed as `&fn` borrows what it captures.** It uses the variables where they are, moves nothing, and is gone when the call returns:

```ferro
fn repeat(times: int, f: &fn(int)) {
    for i in 0..times { f(i) }
}

fn main() {
    let names = vec["ann", "bob"]
    repeat(2, fn(i) { println("{}", names[i]) })
    println("{}", names.len())  // 2, since `names` is still here
}
```

Take a `&fn(..)` in a function that only calls what it is given. Take a `fn(..)` in one that keeps it.

## Closures that change something

A closure that changes a captured variable is a `mut fn(..)`, and its borrowed form is `&mut fn(..)`:

```ferro
fn each(v: &Vec[int], f: &mut fn(int)) {
    for x in v { f(*x) }
}

fn ticker() -> mut fn() -> int {
    var n = 0
    fn() { n += 1; n }  // owns its `n`
}

fn main() {
    var sum = 0
    each(&vec[1, 2, 3], fn(x) { sum += x })  // changes `sum` out here
    println("{}", sum)                       // 6

    var tick = ticker()
    tick()
    println("{}", tick())  // 2
}
```

Changing something counts, and so do assigning, borrowing it `&mut` and calling a `&mut self` method on it. Using such a closure where a plain `fn` or `&fn` is expected is E0302.

To call a `mut fn`, you need to be allowed to change it, as with a `&mut self` method: it has to be in a `var`, in a field of one, or behind a `&mut` (E0302 otherwise).

If a stored closure changes a number, it takes the variable, so that there is only one: using it outside afterwards is E0301.

### The four types

| Type | Owned or borrowed | May change what it captured | Can be passed as |
|---|---|---|---|
| `fn(A) -> B` | owned | no | `mut fn`; `&f` as `&fn` or `&mut fn` |
| `mut fn(A) -> B` | owned | yes | `&mut f` as `&mut fn` |
| `&fn(A) -> B` | borrowed | no | `&fn`, `&mut fn` |
| `&mut fn(A) -> B` | borrowed | yes | `&mut fn` |

A function that changes nothing can be used where a changing one is allowed, but not the other way round: a `&mut fn` is never a `&fn` (E0202), because a `&fn` may be called again while it is already running.

A `&fn` parameter accepts all of these:

```ferro
fn twice(f: &fn(int) -> int, x: int) -> int { f(f(x)) }

fn double(x: int) -> int { x * 2 }

fn four_times(f: &fn(int) -> int, x: int) -> int {
    twice(f, twice(f, x))  // passes the borrowed function on
}

fn main() {
    let add_one: fn(int) -> int = fn(x) => x + 1
    println("{} {}", twice(double, 1), twice(&double, 1))          // 4 4
    println("{} {}", twice(&add_one, 1), four_times(&add_one, 1))  // 3 5
    println("{}", twice(fn(x) => x * x, 3))                        // 81
}
```

## The rules of ownership

[The rules for references](10-ownership.md#aliasing) hold for closures too. A borrowing closure counts as an argument that borrows everything its body uses, for the whole call:

```ferro
fn each(v: &Vec[int], f: &mut fn(int)) {
    for x in v { f(*x) }
}

fn main() {
    var v = vec[1, 2, 3]
    each(&v, fn(x) { v.push(x) })  // error[E0303]: `v` is borrowed by the call
}
```

`each` walks through `v` while the closure would make it grow. Collect the new values and add them after the call. Different fields don't get in each other's way, so `self.items.map(fn(x) { self.total += x })` is fine.

**A borrowed function can't be kept.** `&fn(..)` and `&mut fn(..)` are references: they can only be parameters, and storing or returning one is E0310. The same goes for a stored closure that captures a reference, since it could outlive what it points to:

```ferro
fn counter(v: &Vec[String]) -> fn() -> int {
    fn() => v.len()  // error[E0310]: a closure that is stored can't capture a reference
}
```

Capture a copy of what is needed instead: `let n = v.len()`, then `fn() => n`.

**A closure can't give away what it captured** (E0311). It may run again, and then the value would be gone:

```ferro
let name = "Ada"
let get = fn() => name           // error[E0311]: moves `name` out of the closure
let copy = fn() => name.clone()  // fine
```

The exceptions are the methods that call a closure at most once, below.

**Functions can be moved, but not copied or compared.** They have no `.clone()` (E0241), because what a closure captured may have none, and none of the traits `Eq`, `Ord`, `Hash` and `Display`. A trait can't be implemented for them either. A function value is dropped, with everything it captured, like any other value. `{:?}` prints `<fn>`.

To share one function between several owners, put it in an [`Rc`](18-rc.md): `Rc[fn(int) -> int]`. A `mut fn` in an `Rc` can't be called, because the contents of an `Rc` can't change.

## Methods that take functions

[`Option` and `Result`](12-option-and-result.md#methods-that-take-a-function) and [`Vec`](14-vectors.md#methods-that-take-a-function) have methods that take a function:

```ferro
type User struct { name: String, age: int }

fn main() {
    var users = vec[
        User { name: "Ada", age: 36 },
        User { name: "Bob", age: 12 },
        User { name: "Cleo", age: 51 },
    ]
    users.sort_by(fn(a, b) => a.age < b.age)             // is `a` before `b`?
    println("{:?}", users.map(fn(u) => u.name.clone()))  // ["Bob", "Ada", "Cleo"]

    let adults = users.filter(fn(u) => u.age >= 18)
    println("{}", adults.len())  // 2

    let title = "Dr. "
    println("{:?}", Some("Ada").map(fn(name) => title + name))  // Some("Dr. Ada")
}
```

The methods of `Option` and `Result` call their function at most once. So a closure that is written as their argument may move out what it captured, as `unwrap_or_else(fn() => fallback)` does. Such a value is taken when the closure is made, whether or not it runs.

## Generic code

A function that takes functions is often [generic](19-generics.md). The type parameters follow from the arguments, first from those that aren't closures, then from what the closures return:

```ferro
fn fold[T, A](v: &Vec[T], start: A, f: &fn(A, &T) -> A) -> A {
    var acc = start
    for x in v { acc = f(acc, x) }
    acc
}

fn compose[A, B, C](f: fn(A) -> B, g: fn(B) -> C) -> fn(A) -> C {
    fn(x) => g(f(x))
}

fn main() {
    println("{}", fold(&vec[1, 2, 3], 0, fn(sum, x) => sum + *x))    // 6
    println("{}", fold(&vec["a", "b"], "", fn(all, s) => all + *s))  // ab
    let shout = compose(fn(n: int) => format("{}", n), fn(s) => s + "!")
    println("{}", shout(42))  // 42!
}
```

## What it costs

A call through a function value is an indirect call, like a call through a function pointer in C. A borrowing closure keeps its captures on the stack and allocates nothing. A stored closure that captures something has one allocation, which is freed with it. A named function, or a closure without captures, needs none.

## Example

[`examples/closures.fe`](../../../../../examples/closures.fe) is a shop that tells its handlers about every sale: some of them count, its rules are functions in a struct, and its reports use `map`, `filter` and `sort_by`.
