# 7. Structs and methods

## Declaring a struct

A struct groups named fields into one type:

```ferro
type Point struct {
    x: int
    y: int
}
```

Write one field per line, or separate fields with commas: `type Point struct { x: int, y: int }`. A field can have any type, including tuples and other structs, and a struct may use types declared later in the file. A struct can't contain itself, directly or through other structs or tuples (E0229): its size would be infinite. Recursive data will be possible with `Box[T]`, which comes with ownership.

A struct with no fields is written `type Empty struct {}`.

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
if p == origin { ... }                  // `origin` is a variable
while (Point { x: 0, y: 0 }).x < n { }  // parentheses allow the literal
```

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

For now a struct is copied when it is assigned or passed. With ownership (Plan 3), structs will **move** instead: after `let b = a`, `a` can no longer be used, and you write `a.clone()` to keep both.

## Printing

`{:?}` prints a struct like Rust's derived `Debug`:

```ferro
println("{:?}", Point { x: 3, y: 4 })   // Point { x: 3, y: 4 }
println("{:?}", Empty {})               // Empty
```

`{}` doesn't work on structs (E0218), and neither do `==` and `<` (E0219). Compare the fields instead.

## Methods

*Planned* (next): `impl` blocks with methods and associated functions.
