---
title: Structs and methods
description: "Declaring structs, literals, fields, impl blocks, methods and Self."
sidebar:
  label: 7. Structs and methods
---

## Declaring a struct

A struct groups named fields into one type:

```ferro
type Point struct {
    x: int
    y: int
}
```

Write one field per line, or separate fields with commas: `type Point struct { x: int, y: int }`. A field can have any type, including tuples and other structs, and a struct may use types declared later in the file. A struct can't contain itself, directly or through other structs or tuples (E0229): its size would be infinite. A struct can hold itself through a box, though: `next: Box[Node]` (see [Boxes](11-boxes.md#recursive-types)).

A struct with no fields is written `type Empty struct {}`. A struct can leave the types of its fields open, as in `type Pair[A, B] struct { first: A, second: B }`: see [Generics](19-generics.md#generic-types).

In a program of several [packages](23-packages.md#public-and-private), a type, a field and a method can only be used by the others if it says `pub`: `pub type Point struct { pub x: int }`.

A type can't be named after a built-in type such as `int`, `bool` or `char` (E0212).

## Creating values

A struct literal names the type and gives every field a value, in any order:

```ferro
let p = Point { x: 1, y: 2 }
let q = Point {
    y: 4,
    x: 3,
}
```

If a variable has the same name as a field, `Point { x, y }` is short for `Point { x: x, y: y }`.

Every field must be given exactly once. A missing field is E0221, a field the struct doesn't have is E0224, and a field given twice is E0223. Initializers run in the order they are **written**, so in `Pair { b: f(), a: g() }` the call `f()` happens first.

### Struct literals in conditions

In the condition of `if` and `while`, `Name {` starts the body of the `if`, not a struct literal (the same rule as Rust). Wrap the literal in parentheses when you need one there:

```ferro
if p.x == origin.x { ... }              // no literal: works as written
while (Point { x: 0, y: 0 }).x < n { }  // parentheses allow the literal
```

Without the parentheses, `while Point { x: 0, y: 0 }.x < n { }` would read `{ x: 0, y: 0 }` as the loop body. The same goes for `if p == Point { x: 0, y: 0 } { }`: write `if p == (Point { x: 0, y: 0 }) { }`.

## Fields

Read a field with `.name`. Fields of a `var` struct can be assigned, at any depth:

```ferro
var r = Rect { min: Point { x: 0, y: 0 }, max: Point { x: 3, y: 4 } }
r.max.x = 10
r.min.y -= 2
```

Assigning a field of a `let` struct is E0208, the same as assigning the variable itself. Reading a field that doesn't exist is E0224.

## Structs in functions

Structs can be passed to and returned from functions:

```ferro
fn area(r: Rect) -> int {
    (r.max.x - r.min.x) * (r.max.y - r.min.y)
}

fn origin() -> Point {
    Point { x: 0, y: 0 }
}
```

A struct **moves** when it is assigned, passed or returned: after `let b = a`, `a` can no longer be used (E0301). Write `let b = a.clone()` to keep both. See [Moves](10-ownership.md#moves).

## Printing

`{:?}` prints a struct like Rust's derived `Debug`:

```ferro
println("{:?}", Point { x: 3, y: 4 })   // Point { x: 3, y: 4 }
println("{:?}", Empty {})               // Empty
```

`{}` works once the struct [says how it prints](20-traits.md#printing-your-own-types), and is E0218 until then.

## Comparing

`==` and `<` work on a struct once its type implements `Eq` and `Ord` (E0219 before that). An empty `impl` compares field by field, in the order of the declaration:

```ferro
type Version struct { major: int, minor: int }
impl Eq for Version {}
impl Ord for Version {}

fn main() {
    let (a, b) = (Version { major: 1, minor: 9 }, Version { major: 2, minor: 0 })
    println("{} {}", a == b, a < b)    // false true
}
```

The [traits chapter](20-traits.md#comparing-and-hashing) shows how to compare in another way.

## Methods

An `impl` block attaches functions to a type:

```ferro
type Counter struct {
    n: int
    step: int
}

impl Counter {
    fn new(step: int) -> Self {        // associated function: no `self`
        Self { n: 0, step }
    }

    fn get(&self) -> int {             // reads the counter
        self.n
    }

    fn bump(&mut self) {               // modifies the counter
        self.n += self.step
    }

    fn into_parts(self) -> (int, int) { // takes the whole value
        (self.n, self.step)
    }
}
```

Inside an `impl` block, `Self` is another name for the type, both as a type (`-> Self`) and in struct literals (`Self { ... }`).

### Calling methods

A function whose first parameter is `self`, `&self` or `&mut self` is a **method**, called on a value with `.`. A function without one is an **associated function**, called on the type:

```ferro
var c = Counter.new(5)     // associated function
c.bump()                   // method
println("{}", c.get())     // 5
```

The first parameter decides what the method receives:

| Receiver | The method gets | Can modify the value? |
|---|---|---|
| `&self` | a reference to the value | no |
| `&mut self` | a mutable reference to the value | yes, and the caller sees the change |
| `self` | the value itself, moved in | only its own value |

You never write `&` at the call site: `c.bump()` borrows `c` automatically. Calling a `&mut self` method needs a value you're allowed to modify, so `c` must be a `var` (E0302 otherwise). Inside a method, `self.field` reads and writes go through the reference; assigning a field through `&self`, and calling a `&mut self` method from a `&self` method, are E0302. A by-value `self` takes the value, so the caller can't use it after the call (call it on `c.clone()` to keep `c`). Like any parameter, `self` is immutable and can't be declared with `var`; to change it, move it into a variable first (`var s = self`), which is what the E0208 and E0302 hints suggest. Functions can take references too; see [chapter 10](10-ownership.md).

A method can be called on any expression of the right type, including a temporary: `Counter.new(2).get()`, or `Rect { w: 2.0, h: 0.25 }.area()`.

A method is also a [value](21-closures.md#function-types), under the name of its type: `Counter.get` is a `fn(&Counter) -> int`, and can be passed to a function or stored.

A field can hold a function. It is called like a method, `button.on_click(3)`:

```ferro
type Button struct {
    label: String
    on_click: fn(int) -> String
}

fn times(n: int) -> String { format("{} times", n) }

fn main() {
    let b = Button { label: "ok", on_click: times }
    println("{}: {}", b.label, b.on_click(3))    // ok: 3 times
}
```

If the field holds a `mut fn`, which may change what it captured, calling it needs a value you're allowed to modify, like a `&mut self` method.

Calling a method on the type (`Counter.get()`) or an associated function on a value (`c.new(1)`) is E0232. Unknown methods are E0225.

### Rules

- `impl` works for structs declared in the same package. For a generic struct, write `impl[T] Stack[T]` ([chapter 19](19-generics.md#methods)). A type may have several `impl` blocks; all names across them must be different, also from those of the fields that hold functions (E0212). Two different types may each have a method with the same name.
- Methods can't be defined for built-in types such as `int` (E0230), except through a [trait](20-traits.md) of your own: `impl Show for int`.
- A method that several types share, or that generic code should call, belongs in a trait: `impl Shape for Rect` ([chapter 20](20-traits.md)). A type's own methods come before those of its traits.
- A `self` parameter outside an `impl` block or a trait is E0231.
- Methods and associated functions aren't free functions: inside `impl Counter`, call `Counter.new(...)` or `Self.new(...)`, not `new(...)`.
- `{:?}` and field access work through `self` the same as on a value: `println("{:?}", self)` prints the struct.
