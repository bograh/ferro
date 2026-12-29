---
title: Expressions and operators
description: "Arithmetic, comparison, logic, precedence and blocks."
sidebar:
  label: 3. Expressions and operators
---

## Operators

| Precedence (low to high) | Operators | Operand types | Result |
|---|---|---|---|
| 1 | `\|\|` | `bool` | `bool` (short-circuit) |
| 2 | `&&` | `bool` | `bool` (short-circuit) |
| 3 | `==` `!=` | two values of the same type, if it has `Eq`; see below | `bool` |
| 3 | `<` `<=` `>` `>=` | two values of the same type, if it has `Ord`; see below | `bool` |
| 4 | `\|` | integers or `bool` | same type (bitwise or) |
| 5 | `^` | integers or `bool` | same type (bitwise xor) |
| 6 | `&` | integers or `bool` | same type (bitwise and) |
| 7 | `<<` `>>` | an integer, shifted by any integer type | the left type (`>>` is arithmetic for signed types) |
| 8 | `+` `-` | numbers of the same type; `+` also joins two `String`s (see [Strings](13-strings.md#operators)) | same type |
| 9 | `*` `/` `%` | numbers of the same type | same type |
| prefix | `-` | a signed integer or a float | same type |
| prefix | `!` | `bool` or an integer | logical not for `bool`, bitwise not for integers |
| prefix | `&` `&mut` | a place (or any value, borrowed from a temporary) | `&T` / `&mut T`; see [chapter 10](10-ownership.md) |
| prefix | `*` | `&T` or `&mut T` | the `T` it points to |
| postfix | `f(args)`, `x.method(args)` | | a call; see [conversions](02-values-and-variables.md#no-implicit-conversions) for the `as_` methods |
| postfix | `v[i]` | a `Vec` and an `int` | the element at index `i`, a place; see [chapter 14](14-vectors.md#indexing) |
| postfix | `e?` | an `Option` or a `Result` | the value inside `Some` or `Ok`, or an early return; see [chapter 12](12-option-and-result.md#the--operator) |

Using an operator on a type it doesn't support, such as `true + true`, `-x` with `x: u8`, or `*x` with `x: int`, is error E0219. Operators don't look through references: compare `*a == *b`, not `a == b`. Both sides of a binary operator must have the same type, except for the shift amount.

`==` and `!=` compare numbers, `bool`, `char`, `()`, `String`, and tuples, `Option`s, `Result`s, vectors, boxes and `Rc`s whose parts can be compared. `<`, `<=`, `>` and `>=` do the same, except for `()`. A struct or enum can be compared once its type implements the trait `Eq` or `Ord`, for which `impl Eq for Point {}` is enough. [Chapter 20](20-traits.md#comparing-and-hashing) says how values with parts are compared.

Binary operators group left to right: `10 - 4 - 3` is `(10 - 4) - 3`. Use parentheses to override precedence. Prefix operators bind tighter than binary ones and looser than calls, field access, indexing and `?`: `*p.x` is `*(p.x)`, `&v[0]` is `&(v[0])`, `-x?` is `-(x?)`, and `-*r * 2` is `(-(*r)) * 2`. `&&x` is `&(&x)`.

`a..b` is not an operator: a range is only allowed as what a [`for` loop](04-functions-and-control-flow.md#for) iterates over, and `..` anywhere else is E0103. Its bounds are whole expressions, so `for i in 0..n + 1` counts up to `n`.

Assignment is an expression of type `()`, so assignments don't chain: `a = b = 1` parses, but it is a type error (E0202), because `b = 1` has type `()`.

`&&` and `||` evaluate their right side only when needed:

```ferro
if n != 0 && total / n > 10 { ... }   // no division when n is 0
```

Integer `/` truncates toward zero and `%` takes the sign of the left operand: `-7 / 2` is `-3` and `-7 % 2` is `-1`. Float `%` is the remainder of truncated division too: `7.5 % 2.0` is `1.5`. Float division by zero doesn't panic; it produces `inf`, `-inf` or `NaN` as IEEE 754 specifies. For what happens on overflow or division by zero, see [chapter 5](05-printing-panics-and-overflow.md#runtime-checks).

## Evaluation order

Operands and arguments are evaluated left to right, and each value is fixed when it is evaluated:

```ferro
var x = 1
let y = x + { x = 10; x }  // y == 11: the left `x` was read before the block ran
```

Compound assignment is the exception: `x += e` evaluates the right side `e` first and only then reads `x`. After `var x = 1`, `x += { x = 5; 1 }` leaves `x == 6`, because the block ran first and the read of `x` saw 5.

## Blocks are expressions

A block `{ ... }` runs its statements in order. Its value is its last expression, provided that expression is **not** followed by `;`:

```ferro
let area = {
    let w = 4
    let h = 5
    w * h  // the block's value: 20
}
```

A block with no final expression has type `()`. `if`, `loop` and blocks are all expressions, so they can appear anywhere a value can. See [chapter 4](04-functions-and-control-flow.md).
