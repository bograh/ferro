---
title: Enums
description: "Declaring enums, variants with fields, and building enum values."
sidebar:
  label: 8. Enums
---

## Declaring an enum

An enum is a type whose value is exactly one of several **variants**. A variant can be a plain name (a *unit variant*) or can carry fields:

```ferro
type Shape enum {
    Circle(r: f64)
    Rect(w: f64, h: f64)
    Empty
}
```

Write one variant per line, or separate them with commas: `type Color enum { Red, Green, Blue }`. Variant fields have names, and their types can be anything, including structs, tuples and other enums. An enum may use types declared later in the file.

An enum can't contain itself, directly or through its fields (E0229), because its size would be infinite. Recursive types like lists and trees hold themselves through a box: `Cons(head: int, tail: Box[List])` (see [Boxes](11-boxes.md#recursive-types)).

Two variants with the same name are E0233. Two fields with the same name inside one variant are E0228.

The language provides two enums of its own, `Option[T]` and `Result[T, E]`, whose variants `Some`, `None`, `Ok` and `Err` are written without a type name. They have a chapter of their own: [Option and Result](12-option-and-result.md). Your own enums can take type arguments too: see [Generics](19-generics.md#generic-types).

## Creating values

Write the enum name, a dot and the variant. A variant with fields is called like a function, with the field values in declaration order:

```ferro
let a = Shape.Circle(1.5)
let b = Shape.Rect(2.0, 3.0)
let c = Shape.Empty
```

When the expected type is already known to be an enum, you can leave out the enum name. Examples are a `let` with a type annotation, a function argument, a return value, or the right side of an assignment:

```ferro
let s: Shape = Circle(1.0)

fn pick(n: int) -> Color {
    if n == 0 { Red } else { Blue }
}
```

Unqualified names are looked up as variables and functions first, so a local variable or parameter called `Red` hides the variant. Declaring one is allowed: `let Red = 5` is an ordinary variable, because the value isn't an enum (see [chapter 9](09-pattern-matching.md#variant-names)). Without an expected type, `Circle(1.0)` is an unknown name (E0201), and the error suggests `Shape.Circle`.

Mistakes in construction:

| Mistake | Error |
|---|---|
| `Shape.Triangle(1.0)`: no such variant | E0234 |
| `Shape.Circle` without arguments, `Shape.Empty()` with them | E0235 |
| `Shape { r: 1.0 }`: an enum isn't built with a struct literal | E0235 |
| `Shape.Circle(1.0, 2.0)`: wrong number of fields | E0203 |

## Methods

`impl` works on enums exactly as it does on structs (see [chapter 7](07-structs-and-methods.md#methods)). An associated function can't have the same name as a variant (E0212):

```ferro
impl Shape {
    fn square(side: f64) -> Shape {
        Shape.Rect(side, side)
    }
}
```

## Printing

`{:?}` prints an enum the way it was built: `Circle(1.5)`, `Rect(2.0, 3.0)`, `Empty`. `{}` works once the enum [says how it prints](20-traits.md#printing-your-own-types), and is E0218 until then.

## Comparing

Like structs, enums are compared once their type implements `Eq` and `Ord` (E0219 before that). Two values are equal if they are the same variant with equal fields. A variant that is declared earlier is less than a later one:

```ferro
type Level enum { Info, Warning(line: int), Error }
impl Eq for Level {}
impl Ord for Level {}

fn main() {
    println("{}", Level.Warning(3) == Level.Warning(4))                              // false
    println("{} {}", Level.Info < Level.Error, Level.Warning(3) < Level.Warning(4))  // true true
}
```

See [comparing and hashing](20-traits.md#comparing-and-hashing).

## Using enum values

You can't read a variant's fields with `.` (`s.r` is E0224), because the compiler can't know which variant `s` holds. To look inside an enum, use `match` or `if let`, described in [chapter 9](09-pattern-matching.md):

```ferro
fn area(s: Shape) -> f64 {
    match s {
        Circle(r) => 3.14159 * r * r
        Rect(w, h) => w * h
        Empty => 0.0
    }
}
```

## How enums are represented

An enum is compiled to a C struct that holds a 32-bit tag (the variant's index in declaration order) and a union with one member for each variant that has fields. A value of an enum is as large as its largest variant plus the tag.
