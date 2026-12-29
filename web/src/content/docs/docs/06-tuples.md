---
title: Tuples
description: "Tuple values and types, field access, and taking tuples apart with let."
sidebar:
  label: 6. Tuples
---

A tuple groups a fixed number of values, which may have different types:

```ferro
let point = (3, -4)           // (i64, i64)
let entry = ('x', 2.5, true)  // (char, f64, bool)
```

The type of a tuple is written the same way: `(i64, i64)`, `(char, f64, bool)`. A tuple with one element needs a trailing comma, `(5,)`, because `(5)` is just `5` in parentheses. The empty tuple `()` is the unit type from [chapter 2](02-values-and-variables.md).

## Reading and writing fields

Fields are numbered from 0 and accessed with `.0`, `.1` and so on:

```ferro
let t = (1, (2.5, 'z'))
println("{} {}", t.0, t.1.1)  // 1 z
```

Asking for a field that doesn't exist (`t.2` on a pair) is error E0224. Fields of a `var` tuple can be assigned:

```ferro
var pair = (1, 2)
pair.0 = 10
pair.1 += pair.0         // pair is now (10, 12)
pair = (pair.1, pair.0)  // swap: the right side is built before the assignment
```

## Destructuring with `let`

The left side of `let` is a pattern, so a tuple can be taken apart into variables:

```ferro
fn divmod(a: int, b: int) -> (int, int) {
    (a / b, a % b)
}

let (q, r) = divmod(17, 5)       // q == 3, r == 2
let (_, (x, _)) = (1, (2.5, 'z'))  // x == 2.5; `_` skips a part
var (lo, hi) = (0, 10)           // with `var`, every variable it binds is mutable
```

The pattern must have the same shape as the value: `let (a, b) = (1, 2, 3)` is a type error (E0202).

## Tuples in functions

Tuples can be passed to and returned from functions like any other value. This is the usual way to return more than one result:

```ferro
fn swap(p: (int, bool)) -> (bool, int) {
    (p.1, p.0)
}
```

## Printing

Tuples can't be printed with `{}` (E0218), whatever is in them, but `{:?}` prints them, recursively, the same way Rust does:

```ferro
println("{:?}", (255, (2.5, 'z'), ()))  // (255, (2.5, 'z'), ())
println("{:?}", (42,))                  // (42,)
```

## Copying and moving

A tuple of scalars (or references) is copied when it is assigned or passed. A tuple that holds a struct or an enum *moves* instead, like the values inside it; see [Moves](10-ownership.md#moves).

## Comparing

Two tuples of the same type can be compared if their elements can. `==` compares all of them. `<`, `<=`, `>` and `>=` go by the first element that differs:

```ferro
println("{} {}", (1, 'a') == (1, 'a'), (1, 'a') < (1, 'b'))  // true true
println("{}", (2, "a") < (1, "b"))                           // false
```

An element that can't be compared makes it E0219. See [chapter 20](20-traits.md#comparing-and-hashing).
