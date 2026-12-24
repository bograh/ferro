---
title: Values and variables
description: "Types, number literals, conversions, let and var, assignment and scope."
sidebar:
  label: 2. Values and variables
---

## Types

| Type | Values | Notes |
|---|---|---|
| `i8` `i16` `i32` `i64` | signed integers of 8 to 64 bits | `int` is another name for `i64` |
| `u8` `u16` `u32` `u64` | unsigned integers of 8 to 64 bits | `uint` is another name for `u64` |
| `f32` `f64` | IEEE 754 floating point | |
| `bool` | `true`, `false` | |
| `char` | one Unicode scalar value, e.g. `'a'`, `'é'`, `'\u{1F600}'` | 32 bits |
| `()` | `()` | "Unit": the type of expressions that produce no useful value |

Error messages print `int` as `i64` and `uint` as `u64`, because they are the same types.

### Number literals take their type from context

A literal such as `5` or `2.5` has no fixed type. It takes the type its context expects, and defaults to `i64` (integers) or `f64` (floats) when nothing constrains it:

```ferro
let a = 5             // i64
let b: u8 = 5         // u8
let c: f32 = 2.5      // f32
let d = b + 1         // u8: `1` takes the type of `b`
let e = 1 + b         // u8 as well
fn half(x: u16) -> u16 { x / 2 }
let f = half(10)      // `10` is a u16 argument
```

A literal that doesn't fit its type is an error (E0205): `let x: u8 = 256`. A minus sign in front of a literal is part of the literal, so `let x: i8 = -128` and `let m = -9223372036854775808` (the smallest `i64`) both work. An integer literal can never be a float: `let x: f64 = 1` is an error; write `1.0`.

### No implicit conversions

There is **no nil** and there are **no implicit conversions** between values. Both operands of an arithmetic operator must have the same type, so `a + b` with `a: u8` and `b: i32` is an error (E0202). Convert explicitly with an `as_` method:

| Method | Converts to |
|---|---|
| `x.as_i8()` … `x.as_i64()`, `x.as_int()` | a signed integer |
| `x.as_u8()` … `x.as_u64()`, `x.as_uint()` | an unsigned integer |
| `x.as_f32()`, `x.as_f64()` | a float |
| `x.as_char()` | a `char`; only from `u8` |

The conversions behave like Rust's `as`:

- Integer to integer keeps the low bits: `300.as_u8()` is `44` and `(-1).as_u32()` is `4294967295`.
- Float to integer drops the fraction (rounding toward zero) and saturates at the target's limits: `2.9.as_i64()` is `2`, `1e10.as_i32()` is `2147483647`, `(-5.0).as_u8()` is `0`. NaN becomes `0`.
- Integer to float rounds to the nearest representable value.
- `bool` and `char` convert to any integer type (`true.as_int()` is `1`, `'A'.as_u32()` is `65`).

Other conversions, such as `bool` to `f64` or `char` to `f64`, are errors (E0226). A method call binds tighter than a minus sign, so `-5.0.as_u8()` means `-(5.0.as_u8())`; write `(-5.0).as_u8()`.

The only automatic conversions are between reference types, for arguments: a `&mut T` can be passed where a `&T` is expected, for example (see [Passing references to functions](10-ownership.md#passing-references-to-functions)).

Tuples, structs and enums have chapters of their own, and so do [`Option` and `Result`](12-option-and-result.md) [`String`](13-strings.md), the text type, and [`Vec`](14-vectors.md), the growable list.

## `let` and `var`

`let` creates an immutable binding and `var` a mutable one:

```ferro
let answer = 42
var count = 0
count += 1          // ok
answer = 43         // error[E0208]: cannot assign to immutable variable `answer`
```

The compiler infers the type from the initializer. You can also write it out:

```ferro
let limit: int = 100
let done: bool = false
let ratio: f64 = 0.75
```

Every variable must be initialized when it is declared.

### Discarding a value with `_`

`let _ = expr` evaluates `expr` and throws the result away without creating a variable. Use it to call a function only for its side effects and make it clear that the result is ignored on purpose:

```ferro
let _ = compute()
```

`_` is not a variable: you can't read it, and you can write `let _ = ...` as many times as you like. The left side of `let` is a *pattern*; `_` and a plain name are the two simplest patterns. Tuple and struct patterns can take a value apart; see [chapter 9](09-pattern-matching.md#patterns-in-let).

## Assignment

`=` and the compound forms `+=`, `-=`, `*=`, `/=` and `%=` work only on `var` bindings. An assignment is an expression of type `()`.

## Scope and shadowing

A variable is visible from its declaration to the end of the enclosing block. An inner block may declare a variable with the same name, which hides the outer one until the inner block ends. The new one can even have a different type:

```ferro
let x = 1
{
    let x = true
    println("{}", x)     // true
}
println("{}", x + 1)     // 2
```

A `let` can also shadow an earlier variable in the same block. The initializer still sees the old one: `let x = x + 1`.
